//! The router's status glue, through the router: the needs-you count and
//! the poll.

use std::time::Duration;

use witty_core::{
    ReportState, Status, StatusInput, StatusReport, TerminalId, UnixSeconds, WindowId, WorkspaceId,
};
use witty_protocol::{AttentionView, ClientMsg, ServerMsg, StatusView};

use crate::router::test_support::{RouterHarness, router};
use crate::router::{Router, RouterMsg};

/// A router whose window `w` holds a workspace with `n` terminals (one
/// per tab), each registered on the status board.
fn router_with_terminals(n: usize) -> (Router, WorkspaceId, Vec<TerminalId>) {
    let mut r = router();
    let (ws, _) = r.model.attach_window(WindowId::from(1)).unwrap();
    for _ in 1..n {
        let _ = r.model.new_tab(ws, None);
    }
    let ts = r.model.workspace(ws).expect("workspace").terminals();
    assert_eq!(ts.len(), n);
    for t in &ts {
        r.status.register(*t, r.now.at);
    }
    (r, ws, ts)
}

#[test]
fn needs_you_count_follows_status_attention_and_closing() {
    let (mut r, _, ts) = router_with_terminals(2);
    assert_eq!(r.needs_you_count(), 0);
    for t in &ts {
        r.status_input(*t, report(ReportState::Blocked));
    }
    assert_eq!(r.needs_you_count(), 2);
    // Muted: no longer counted.
    r.set_attention(ts[0], AttentionView::Muted);
    assert_eq!(r.needs_you_count(), 1);
    // Watched still counts.
    r.set_attention(ts[0], AttentionView::Watched);
    assert_eq!(r.needs_you_count(), 2);
    r.set_attention(ts[0], AttentionView::Muted);
    // Closed: gone from the count.
    let fx = r.model.close_terminal(ts[1], UnixSeconds(0));
    r.apply(fx);
    assert_eq!(r.needs_you_count(), 0);
}

#[test]
fn needs_you_count_spans_workspaces_so_a_move_keeps_it() {
    let (mut r, ws1, ts) = router_with_terminals(2);
    let (ws2, _) = r.model.attach_window(WindowId::from(2)).unwrap();
    r.status_input(ts[0], report(ReportState::Blocked));
    assert_eq!(r.needs_you_count(), 1);
    let tab = r.model.workspace(ws1).expect("ws1").tabs[0].id;
    let _ = r
        .model
        .move_tab_to_workspace(ws1, tab, ws2, None, UnixSeconds(0));
    assert!(
        r.model
            .workspace(ws2)
            .expect("ws2")
            .terminals()
            .contains(&ts[0]),
        "the terminal moved"
    );
    assert_eq!(r.needs_you_count(), 1, "counted once, in either workspace");
}

fn report(state: ReportState) -> StatusInput {
    StatusInput::Report(StatusReport {
        progress: None,
        state,
        id: None,
        app: None,
        title: None,
        msg: None,
    })
}

/// A program reports Working, then exits: the shell is back in front.
/// The poll that first sees the shell drops Working, and a turn before
/// that poll, however late, does not (moved from `tests/status.rs`,
/// where it waited for real polls on a real shell).
#[test]
fn program_exit_drops_working() {
    let mut h = RouterHarness::new(crate::router::test_support::config());
    h.attach(1, witty_protocol::AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    let poll = h.r.intervals.busy_poll;
    let ms = |d: Duration| u64::try_from(d.as_millis()).expect("a poll in range");
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    let program = h.terminal(t);
    program.set_foreground(Some(shell + 1));
    program.output(b"\x1b]7501;state=working:progress=42\x1b\\");
    h.tick(RouterHarness::at(ms(poll)));
    assert_eq!(
        h.r.status.board().status(t),
        Status::Working,
        "the program's report"
    );
    assert_eq!(
        h.r.status.board().progress(t),
        Some(witty_core::Progress::Running(Some(42)))
    );

    // The program exits just after that poll: the next one is due a
    // whole interval later.
    program.set_foreground(Some(shell));
    h.tick(RouterHarness::at(ms(2 * poll) - 1));
    assert_eq!(
        h.r.status.board().status(t),
        Status::Working,
        "dropped before the poll saw the shell"
    );
    let _ = h.sent(1);
    h.tick(RouterHarness::at(ms(2 * poll)));
    assert_eq!(
        h.r.status.board().status(t),
        Status::Idle,
        "the poll saw the shell"
    );
    assert_eq!(h.r.status.board().progress(t), None);
    let idle = h.sent(1).iter().any(|m| {
        matches!(m, witty_protocol::ServerMsg::Workspace(v)
            if v.tabs[0].status == witty_protocol::StatusView::Idle)
    });
    assert!(idle, "the window was not sent the Idle tab");
}

/// A full reset (`ESC c`) drops the program's status, and the bell
/// then attracts again.
#[test]
fn a_full_reset_drops_the_programs_status_and_frees_the_bell() {
    let mut h = RouterHarness::new(crate::router::test_support::config());
    h.attach(1, witty_protocol::AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    let poll = h.r.intervals.busy_poll;
    let ms = |d: Duration| u64::try_from(d.as_millis()).expect("a poll in range");
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    let program = h.terminal(t);
    program.set_foreground(Some(shell + 1));
    program.output(b"\x1b]7501;state=working\x1b\\");
    h.tick(RouterHarness::at(ms(poll)));
    assert_eq!(h.r.status.board().status(t), Status::Working);

    program.output(b"\x1bc");
    h.tick(RouterHarness::at(ms(2 * poll)));
    assert_eq!(
        h.r.status.board().status(t),
        Status::Idle,
        "the reset dropped it"
    );

    program.output(b"\x07");
    h.tick(RouterHarness::at(ms(3 * poll)));
    assert_eq!(
        h.r.status.board().status(t),
        Status::NeedsYou,
        "the bell attracts with no live record"
    );
}

/// Window 1's terminal, a program in front printing for 3 s on each poll, and
/// the poll parked an hour away: whatever a later message changes, no poll
/// or timer turn sends it.
fn busy_program(h: &mut RouterHarness) -> TerminalId {
    h.attach(1, witty_protocol::AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    let poll = h.r.intervals.busy_poll;
    let ms = |d: Duration| u64::try_from(d.as_millis()).expect("a poll in range");
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    let program = h.terminal(t);
    program.set_foreground(Some(shell + 1));
    let mut at = ms(poll);
    while at <= 3_000 {
        program.output(b"x");
        h.tick(RouterHarness::at(at));
        at += ms(poll);
    }
    h.next_poll = RouterHarness::at(3_600_000).at;
    t
}

/// Whether any `Workspace` of `sent` has a first tab that shows `status`.
fn sent_tab_status(sent: &[ServerMsg], status: StatusView) -> bool {
    sent.iter()
        .any(|m| matches!(m, ServerMsg::Workspace(v) if v.tabs[0].status == status))
}

/// A window's overview subscription hides its panes, and that fires the
/// quiet timer of a program that stopped printing 37 s ago: the message runs
/// before the turn's `tick_status` (`serve.rs`), so the window's tab is sent
/// by the message's own turn or not at all.
#[test]
fn a_timer_a_subscription_fires_reaches_the_windows_tab() {
    let mut h = RouterHarness::new(crate::router::test_support::config());
    let t = busy_program(&mut h);
    let _ = h.sent(1);
    let at = RouterHarness::at(40_000);
    h.msg(
        RouterMsg::FromClient(WindowId::from(1), ClientMsg::SubscribeOverview { on: true }),
        at,
    );
    assert_eq!(h.r.status.board().status(t), Status::GoneQuiet);
    assert!(
        sent_tab_status(&h.sent(1), StatusView::GoneQuiet),
        "window 1 was not sent the GoneQuiet tab"
    );
}

/// Window 1 subscribes and previews the quiet program's terminal, so it
/// counts as shown; ending the preview hides it, which fires the quiet timer
/// in `set_preview`'s own turn: window 1's tab is sent by it.
#[test]
fn a_timer_ending_a_preview_fires_reaches_the_windows_tab() {
    let mut h = RouterHarness::new(crate::router::test_support::config());
    let t = busy_program(&mut h);
    let w1 = WindowId::from(1);
    h.msg(
        RouterMsg::FromClient(w1, ClientMsg::SubscribeOverview { on: true }),
        RouterHarness::at(3_500),
    );
    h.msg(
        RouterMsg::FromClient(
            w1,
            ClientMsg::Preview {
                term: Some(t.into()),
            },
        ),
        RouterHarness::at(3_600),
    );
    assert_ne!(h.r.status.board().status(t), Status::GoneQuiet);
    let _ = h.sent(1);
    h.msg(
        RouterMsg::FromClient(w1, ClientMsg::Preview { term: None }),
        RouterHarness::at(40_000),
    );
    assert_eq!(h.r.status.board().status(t), Status::GoneQuiet);
    assert!(
        sent_tab_status(&h.sent(1), StatusView::GoneQuiet),
        "window 1 was not sent the GoneQuiet tab"
    );
}

/// Window 2 previews the quiet program's terminal while window 1 hides it;
/// window 2 going away hides it, which fires the quiet timer in
/// `forget_connection`'s own turn: window 1's tab is sent by it.
#[test]
fn a_timer_a_departing_preview_fires_reaches_the_windows_tab() {
    let mut h = RouterHarness::new(crate::router::test_support::config());
    let t = busy_program(&mut h);
    let (w1, w2) = (WindowId::from(1), WindowId::from(2));
    h.attach(2, witty_protocol::AttachTo::Default);
    h.msg(
        RouterMsg::FromClient(w1, ClientMsg::SubscribeOverview { on: true }),
        RouterHarness::at(3_500),
    );
    h.msg(
        RouterMsg::FromClient(w2, ClientMsg::SubscribeOverview { on: true }),
        RouterHarness::at(3_550),
    );
    h.msg(
        RouterMsg::FromClient(
            w2,
            ClientMsg::Preview {
                term: Some(t.into()),
            },
        ),
        RouterHarness::at(3_600),
    );
    assert_ne!(h.r.status.board().status(t), Status::GoneQuiet);
    let _ = h.sent(1);
    h.msg(
        RouterMsg::FromClient(w2, ClientMsg::Detach),
        RouterHarness::at(40_000),
    );
    assert_eq!(h.r.status.board().status(t), Status::GoneQuiet);
    assert!(
        sent_tab_status(&h.sent(1), StatusView::GoneQuiet),
        "window 1 was not sent the GoneQuiet tab"
    );
}

/// Window 1 detaches while its terminal's program prints: nothing shows the
/// terminal any more, so the output is new.
#[test]
fn a_detached_windows_terminal_turns_output_into_new_output() {
    let mut h = RouterHarness::new(crate::router::test_support::config());
    h.attach(1, witty_protocol::AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    let poll = h.r.intervals.busy_poll;
    let ms = |d: Duration| u64::try_from(d.as_millis()).expect("a poll in range");
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    let program = h.terminal(t);
    program.set_foreground(Some(shell + 1));
    h.msg(
        RouterMsg::FromClient(WindowId::from(1), ClientMsg::Detach),
        RouterHarness::at(1),
    );
    program.output(b"x");
    h.tick(RouterHarness::at(ms(poll)));
    assert_eq!(h.r.status.board().status(t), Status::NewOutput);
}

/// Window 2 previews window 1's terminal, so it stays seen when window 1
/// detaches.
#[test]
fn a_terminal_another_window_previews_stays_seen_across_a_detach() {
    let mut h = RouterHarness::new(crate::router::test_support::config());
    h.attach(1, witty_protocol::AttachTo::Default);
    h.attach(2, witty_protocol::AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    let poll = h.r.intervals.busy_poll;
    let ms = |d: Duration| u64::try_from(d.as_millis()).expect("a poll in range");
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    let program = h.terminal(t);
    program.set_foreground(Some(shell + 1));
    let w2 = WindowId::from(2);
    let at = RouterHarness::at(1);
    h.msg(
        RouterMsg::FromClient(w2, ClientMsg::SubscribeOverview { on: true }),
        at,
    );
    h.msg(
        RouterMsg::FromClient(
            w2,
            ClientMsg::Preview {
                term: Some(t.into()),
            },
        ),
        at,
    );
    h.msg(
        RouterMsg::FromClient(WindowId::from(1), ClientMsg::Detach),
        at,
    );
    program.output(b"x");
    h.tick(RouterHarness::at(ms(poll)));
    assert_eq!(
        h.r.status.board().status(t),
        Status::Idle,
        "window 2 still shows it"
    );
}
