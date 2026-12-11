//! Review focus 5 of the `Terminals` cut: a terminal that exits while
//! everything else still refers to it.

use jetty_core::{TerminalId, WindowId};
use jetty_protocol::{AttachTo, ClientMsg, MouseEvent, MouseKind, ServerMsg};

use crate::router::test_support::{self, KeeperCall, LIVENESS, RouterHarness};
use crate::router::{Moment, RouterMsg};

fn w(n: u64) -> WindowId {
    WindowId::from(n)
}

/// The `SizeReleased` messages in `sent`.
fn size_releases(sent: &[ServerMsg]) -> usize {
    sent.iter()
        .filter(|m| matches!(m, ServerMsg::SizeReleased { .. }))
        .count()
}

/// Every place the router keeps terminal `t`: its handle, the stopped set,
/// its pending events slot, a re-run, a launched command's start, a held
/// press, a preview and a preview's size hold.
fn references(h: &RouterHarness, t: TerminalId) -> [bool; 8] {
    [
        h.r.terminals.contains(t),
        h.r.terminals.is_stopped(t),
        h.r.terminals.pending().holds(t),
        h.r.terminals.reruns().contains_key(&t),
        h.r.terminals.started(t),
        !h.r.held_presses.is_empty(),
        h.r.connections
            .get(w(2))
            .is_some_and(|c| c.preview() == Some(t)),
        h.r.preview_holds.held_by(t, w(2)),
    ]
}

/// Window 1 shows terminal `t` (beside a second tab, so its workspace
/// survives `t`) with a mouse press held on it; window 2 previews `t` and
/// holds its size; `t` waits to re-run a command, was stopped after a panic
/// (its kill held, so it is still running), and has events left in its slot
/// (as `a_stopped_terminals_events_are_dropped_until_its_exit` leaves them).
/// Its exit clears every reference: ending the preview releases its size
/// hold, so window 1, which still showed `t`, is sent one `SizeReleased`,
/// and the held press is dropped unwritten.
#[test]
fn an_exit_clears_a_stopped_previewed_terminal_with_a_rerun_and_a_held_press() {
    let mut h = RouterHarness::new(test_support::config());
    h.attach(1, AttachTo::Default);
    h.attach(
        2,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let now: Moment = h.r.now;
    // The status and busy polls stay out of these turns.
    h.next_poll = now.at + LIVENESS;
    let t = h.r.connections.terms_of(w(1))[0];
    let wire = jetty_protocol::TerminalId::from(t.get());
    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    assert!(h.r.connections.terms_of(w(1)).contains(&t), "still shown");

    // A press held: reporting on (SGR), then the left button down.
    let script = h.terminal(t);
    script.output(b"\x1b[?1000h\x1b[?1006h");
    let mut press = MouseEvent::default();
    press.kind = MouseKind::Press;
    h.from(
        1,
        ClientMsg::Mouse {
            term: wire,
            event: press,
        },
        now,
    );
    assert_eq!(script.take_written(), b"\x1b[<0;1;1M", "the press");

    // Window 2 previews it and holds its size.
    h.from(2, ClientMsg::SubscribeOverview { on: true }, now);
    h.from(2, ClientMsg::Preview { term: Some(wire) }, now);
    let resize = ClientMsg::Resize {
        term: wire,
        cols: 100,
        rows: 30,
    };
    h.from(2, resize, now);

    // A re-run waiting for its prompt.
    h.r.type_at_first_prompt(t, "make".to_owned());

    // Stopped after a panic: killed (the kill held) and every window told.
    script.hold_kill();
    h.msg(RouterMsg::TermPanicked(t, "snapshot"), now);
    assert_eq!(script.kills(), 1, "killed once");
    // A slot left behind (none is, in the server) still goes at exit.
    assert!(
        h.r.terminals
            .pending()
            .merge(t, vec![jetty_term::TermEvent::Bell])
    );

    assert_eq!(
        references(&h, t),
        // A shell, not a launched command: no start time is kept.
        [true, true, true, true, false, true, true, true],
        "the state before the exit"
    );
    let _ = (h.sent(1), h.sent(2));

    // The exit, delivered after a turn at the same `now`.
    script.exit(None);
    h.tick(now);

    assert_eq!(
        references(&h, t),
        [false; 8],
        "something still refers to it"
    );
    assert!(h.r.model.terminal(t).is_none(), "the model forgot it");
    // The preview's end releases the hold, as any other end of it does: the
    // window showing `t` hears of it once; the previewing window does not.
    let (one, two) = (h.sent(1), h.sent(2));
    assert_eq!(
        (size_releases(&one), size_releases(&two)),
        (1, 0),
        "one size release, to the window showing the terminal"
    );
    assert!(script.take_written().is_empty(), "the press was released");
    assert!(
        h.r.connections.terms_of(w(1)).len() == 1,
        "window 1 keeps its other tab"
    );
}

/// An exit tells every window's session, after the router dropped the
/// handle, so the session forgets the terminal.
#[test]
fn an_exit_tells_every_session_after_the_handle_is_dropped() {
    let mut h = RouterHarness::new(test_support::config());
    h.attach(1, AttachTo::Default);
    h.attach(
        2,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let now: Moment = h.r.now;
    h.next_poll = now.at + LIVENESS;
    let t = h.r.connections.terms_of(w(1))[0];
    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    let _ = (h.sent(1), h.sent(2));
    assert_eq!(h.forgotten, vec![], "nobody told yet");

    h.terminal(t).exit(None);
    h.tick(now);
    let _ = (h.sent(1), h.sent(2));

    assert!(!h.r.terminals.contains(t), "the handle is gone");
    let mut told = h.forgotten.clone();
    told.sort_by_key(|(win, _)| win.get());
    assert_eq!(told, [(w(1), t), (w(2), t)], "every session, once");
}

/// Window 1 with two tabs, under a recording keeper: the harness, the keeper's record, the first tab's terminal and
/// the second tab's, each held on its kill (it runs until its script exits).
fn two_tabs_kept() -> (
    RouterHarness,
    test_support::KeeperCalls,
    TerminalId,
    TerminalId,
) {
    let mut cfg = test_support::config();
    let keeper = test_support::recording_keeper(&mut cfg);
    let mut h = RouterHarness::new(cfg);
    h.attach(1, AttachTo::Default);
    let now: Moment = h.r.now;
    h.next_poll = now.at + LIVENESS;
    let first = h.r.connections.terms_of(w(1))[0];
    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    let second =
        h.r.terminals
            .ids()
            .find(|t| *t != first)
            .expect("the new tab's terminal");
    for t in [first, second] {
        h.terminal(t).hold_kill();
    }
    let _ = h.sent(1);
    (h, keeper, first, second)
}

/// Every way a terminal ends closes it in the keeper (ADR-0037). A terminal stopped after a panic is closed in the
/// keeper as it is stopped (before its kill), and not again when it exits. Scripted terminals have no copies to hold,
/// so none is registered.
#[test]
fn a_terminal_stopped_after_a_panic_is_closed_in_the_keeper_once() {
    let (mut h, keeper, t, _) = two_tabs_kept();
    let now = h.r.now;
    assert!(
        !keeper
            .all()
            .iter()
            .any(|c| matches!(c, KeeperCall::Register(_))),
        "a scripted terminal was registered: {:?}",
        keeper.all()
    );
    h.msg(RouterMsg::TermPanicked(t, "snapshot"), now);
    assert_eq!(h.terminal(t).kills(), 1, "killed");
    assert_eq!(keeper.closes(t), 1, "closed as it was stopped");

    h.terminal(t).exit(None);
    h.tick(now);
    assert!(!h.r.terminals.contains(t), "it exited");
    assert_eq!(keeper.all(), [KeeperCall::Close(t)], "closed once");
}

/// Closing a tab closes its terminal in the keeper, and its exit after the kill does not close it again.
#[test]
fn a_killed_terminal_is_closed_in_the_keeper_once() {
    let (mut h, keeper, _, t) = two_tabs_kept();
    let now = h.r.now;
    let ws = h.r.connections.workspace_of(w(1)).expect("a workspace");
    let tab = h.r.model.workspace(ws).expect("its workspace").tabs[1].id;
    h.from(
        1,
        ClientMsg::CloseTab {
            tab: jetty_protocol::TabId::from(tab.get()),
        },
        now,
    );
    assert_eq!(h.terminal(t).kills(), 1, "killed");
    assert_eq!(keeper.all(), [KeeperCall::Close(t)]);

    h.terminal(t).exit(None);
    h.tick(now);
    assert_eq!(keeper.all(), [KeeperCall::Close(t)], "closed once");
}

/// Ending every terminal (the exit's last step) closes each in the keeper once; one already stopped after a
/// panic was closed then.
#[test]
fn ending_every_terminal_closes_each_in_the_keeper_once() {
    let (mut h, keeper, stopped, live) = two_tabs_kept();
    let now = h.r.now;
    h.msg(RouterMsg::TermPanicked(stopped, "snapshot"), now);
    assert!(h.r.terminals.kill_all(), "clean");
    assert_eq!(keeper.closes(stopped), 1, "{:?}", keeper.all());
    assert_eq!(keeper.closes(live), 1, "{:?}", keeper.all());
}
