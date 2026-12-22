//! The harness's own tests: a router driven at a fake `now`, with scripted
//! terminals.

use witty_core::{Status, TerminalId, WindowId};
use witty_protocol::{AttachTo, ClientMsg, Pos, ServerMsg, StatusView, TerminalView};

use super::{RouterHarness, ends_while_locked, memory_link, router_of};
use crate::ServerConfig;
use crate::term_op::TermAct;

fn recorded_registration(k: &impl crate::TerminalKeeper, calls: &super::KeeperCalls) {
    use super::KeeperCall::{Close, Register};
    crate::testing::keeper::registration(k, || None);
    assert_eq!(
        calls.all(),
        [
            Close(TerminalId::from(2)),
            Register(TerminalId::from(3)),
            Close(TerminalId::from(3))
        ]
    );
}

#[test]
fn recording_keeper_contract() {
    for keeps in [false, true] {
        let k = super::RecordingKeeper(super::KeeperCalls::default(), keeps);
        crate::testing::keeper::empty_start(&k, keeps);
        recorded_registration(&k, &k.0);
        crate::testing::keeper::refused_upgrade(&k);
    }
}

#[test]
fn orphan_keeper_contract() {
    use crate::testing::keeper;

    for whole in [false, true] {
        let k = super::OrphanKeeper::new(&[5], whole);
        let live = keeper::startup(&k, true, whole, &[(5, 4005)], &[]);
        k.exits.lock()[0].send(None).expect("exit");
        keeper::exited(&live[0], None);
        recorded_registration(&k, &k.calls);
        keeper::refused_upgrade(&k);
    }
}

#[test]
fn ending_keeper_contract() {
    use crate::testing::keeper;

    let ended = crate::EndedOrphan {
        id: TerminalId::from(6),
        code: Some(3),
    };
    let k = super::EndingKeeper {
        inner: super::OrphanKeeper::new(&[5], true),
        ended: parking_lot::Mutex::new(vec![ended]),
    };
    let live = keeper::startup(&k, true, true, &[(5, 4005)], &[ended]);
    k.inner.exits.lock()[0].send(Some(8)).expect("exit");
    keeper::exited(&live[0], Some(8));
    recorded_registration(&k, &k.inner.calls);
    keeper::refused_upgrade(&k);
}

/// Window 1 with two tabs, the second active: returns the harness and the
/// first tab's terminal, which no window shows. What the window was sent so
/// far is taken.
fn two_tabs() -> (RouterHarness, TerminalId) {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(1, AttachTo::Default);
    let first = h.r.connections.terms_of(WindowId::from(1))[0];
    h.from(
        1,
        ClientMsg::NewTab { cwd_from: None },
        RouterHarness::at(0),
    );
    assert!(
        !h.r.connections
            .shows(WindowId::from(1))
            .expect("a window")
            .visible()
            .contains(&first),
        "the first tab is still visible"
    );
    let _ = h.sent(1);
    (h, first)
}

/// The busy poll's interval, in milliseconds.
fn poll_ms(h: &RouterHarness) -> u64 {
    u64::try_from(h.r.intervals.busy_poll.as_millis()).expect("a poll interval in range")
}

/// `t`'s status in the last workspace view among `sent`, if one was sent.
fn status_in(sent: &[ServerMsg], t: TerminalId) -> Option<StatusView> {
    sent.iter()
        .rev()
        .find_map(|m| match m {
            ServerMsg::Workspace(v) => Some(v),
            _ => None,
        })
        .and_then(|v| {
            v.terminals
                .iter()
                .find(|tv: &&TerminalView| tv.id == witty_protocol::TerminalId::from(t.get()))
                .map(|tv| tv.status)
        })
}

/// Output scripted into a hidden terminal becomes New output at the poll,
/// judged at the turn's fake `now`. No turn sleeps or reads the clock.
#[test]
fn a_router_turns_scripted_output_into_new_output_at_a_fake_now() {
    let (mut h, hidden) = two_tabs();
    let poll = poll_ms(&h);

    h.terminal(hidden).output(b"hello\r\n");

    h.tick(RouterHarness::at(poll - 1));
    assert_eq!(h.sent(1), [], "sent before the poll was due");

    h.tick(RouterHarness::at(poll));
    assert_eq!(
        status_in(&h.sent(1), hidden),
        Some(StatusView::NewOutput),
        "the poll did not send a view with the hidden terminal's New output"
    );
}

/// #342's order: output arrives, Clear all is pressed before the poll has
/// sampled it, then the poll runs. Clear all holds: the output came before it,
/// so it is seen.
#[test]
fn marking_all_seen_then_a_poll_keeps_them_seen() {
    let (mut h, hidden) = two_tabs();
    let poll = poll_ms(&h);

    h.terminal(hidden).output(b"hello\r\n");
    h.from(1, ClientMsg::MarkAllSeen, RouterHarness::at(1));
    h.tick(RouterHarness::at(poll));

    assert_ne!(
        h.r.status.board().status(hidden),
        Status::NewOutput,
        "output from before Clear all came back as New output at the poll"
    );
    assert_ne!(
        status_in(&h.sent(1), hidden),
        Some(StatusView::NewOutput),
        "a view sent after Clear all shows New output"
    );
}

/// The other order: Clear all is pressed, then output arrives before the poll.
/// That output came after Clear all, so the poll shows it as New output.
#[test]
fn output_after_marking_all_seen_is_new_output_at_the_poll() {
    let (mut h, hidden) = two_tabs();
    let poll = poll_ms(&h);

    h.terminal(hidden).output(b"before\r\n");
    h.from(1, ClientMsg::MarkAllSeen, RouterHarness::at(1));
    h.terminal(hidden).output(b"after\r\n");
    h.tick(RouterHarness::at(poll));

    assert_eq!(
        h.r.status.board().status(hidden),
        Status::NewOutput,
        "Clear all swallowed output that arrived after it"
    );
    assert_eq!(
        status_in(&h.sent(1), hidden),
        Some(StatusView::NewOutput),
        "the poll did not send a view with the later New output"
    );
}

/// `ServerConfig::for_tests` starts no process: a window's terminal is a
/// scripted one, whose shell pid is above any pid Linux gives (2^22).
#[test]
fn for_tests_starts_no_process() {
    let mut r = router_of(ServerConfig::for_tests());
    let w = WindowId::from(1);
    let (link, _inbox) = memory_link(
        w,
        AttachTo::Default,
        crate::QueueBudget::default(),
        std::sync::Arc::default(),
    );

    r.attach(link);

    let t = r.connections.terms_of(w)[0];
    let io = r.terminals.get(t).expect("its terminal");
    assert!(
        io.shell_pid() > 1 << 22,
        "pid {} could be a real process",
        io.shell_pid()
    );
    assert!(
        io.foreground_is_shell(),
        "a scripted shell owns its terminal"
    );
}

/// What a terminal sends the router (here a title, then its exit) reaches it
/// in the next harness call, as the loop's next wake would deliver it.
#[test]
fn the_harness_delivers_what_terminals_send() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(1, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    let _ = h.sent(1);

    h.terminal(t).output(b"\x1b]2;scripted title\x07");
    h.tick(RouterHarness::at(1));
    let titled = h.sent(1).iter().any(|m| match m {
        ServerMsg::Workspace(v) => v
            .tabs
            .iter()
            .any(|tab| tab.title.as_str() == "scripted title"),
        _ => false,
    });
    assert!(titled, "the title never reached the window");

    h.terminal(t).exit(Some(0));
    h.tick(RouterHarness::at(2));
    assert!(
        !h.r.terminals.contains(t),
        "the router still holds the exited terminal"
    );
}

/// A window's connection is cut once when the router lets it go, and not
/// before: the harness counts the cuts of its links.
#[test]
fn the_harness_counts_each_cut_of_a_connection() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Default);
    assert_eq!(h.cuts(1), 0, "cut while attached");

    h.msg(
        crate::router::RouterMsg::ClientGone(WindowId::from(1)),
        RouterHarness::at(1),
    );

    assert_eq!((h.cuts(1), h.cuts(2)), (1, 0), "cuts of windows 1 and 2");
}

/// The router hands a scroll or a resize to the session of the window whose terminal it is, unrun, and waits for no
/// terminal. `sent` keeps it for `ops`.
#[test]
fn the_harness_hands_over_the_ops_of_a_window_unrun() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    let _ = h.sent(1);
    let (term, at) = (t.into(), Pos::default());
    let (cols, rows, offset) = (100, 30, 7);
    let commands = [
        ClientMsg::Resize {
            term,
            cols,
            rows,
            cell_px: None,
        },
        ClientMsg::Scroll { term, delta: 3 },
        ClientMsg::ScrollToBottom { term },
        ClientMsg::ScrollTo { term, at },
        ClientMsg::ScrollToTop { term, at },
        ClientMsg::ScrollToOffset { term, offset },
    ];
    let acts = [
        TermAct::Resize {
            cols,
            rows,
            cell_px: None,
        },
        TermAct::Scroll(3),
        TermAct::ScrollToBottom,
        TermAct::ScrollTo(at),
        TermAct::ScrollToTop(at),
        TermAct::ScrollToOffset(offset),
    ];
    let script = h.terminal(t);

    let waited_for_none = ends_while_locked(&script, || {
        for c in commands {
            // Not window 2's terminal: dropped.
            h.from(2, c.clone(), RouterHarness::at(1));
            h.from(1, c, RouterHarness::at(1));
        }
        h.from(1, ClientMsg::Sync { id: 4 }, RouterHarness::at(1));
    });

    assert!(waited_for_none, "the router waited for the terminal");
    assert_eq!(h.sent(1), [ServerMsg::Synced { id: 4 }]);
    let ops = h.ops(1);
    let got: Vec<(TerminalId, WindowId, TermAct)> = ops
        .iter()
        .map(|op| (op.term(), op.window(), op.act()))
        .collect();
    assert_eq!(got, acts.map(|act| (t, WindowId::from(1), act)));
    assert!(h.ops(1).is_empty(), "handed over once");
    assert!(h.ops(2).is_empty(), "window 2 does not hold the terminal");
    assert_eq!(h.latest(1).expect("attached").queued_msgs(), 0);
}

#[test]
fn counting_fake_rejects_adoption_in_the_terminal_contract() {
    use witty_term::ports::PtyError;
    let error = witty_pty::testing::conformance::rejected_adoption(
        &super::CwdPanicSpawner::default(),
        TerminalId::from(43),
    );
    assert!(
        matches!(error, PtyError::Io { source, .. } if source.kind() == std::io::ErrorKind::Unsupported)
    );
    let (io, _) = super::kill_counting();
    assert_eq!(
        io.keeper_fds().expect_err("no PTY").kind(),
        std::io::ErrorKind::Unsupported
    );
}

#[test]
#[should_panic(expected = "first reply")]
fn the_sinkless_fake_violates_the_terminal_contract() {
    witty_pty::testing::conformance::spawner(&super::CwdPanicSpawner::default(), None);
}
