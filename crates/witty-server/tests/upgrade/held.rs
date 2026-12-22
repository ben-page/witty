use super::*;
use witty_protocol::{CloseTarget, KeyCode, KeyEvent, KeyKind, KeyName, SearchQuery, TerminalId};

fn enter(t: u64) -> ClientMsg {
    ClientMsg::Key {
        term: TerminalId::from(t),
        event: KeyEvent::new(KeyCode::Named(KeyName::Enter), KeyKind::Press),
    }
}

/// Keys typed before the window read `Upgrading` are held in order with the `Sync` behind them, and after an
/// abort written once, in order, before the `Sync` is answered and before the window hears of the abort. (State:
/// `abort_resumes_terminals_and_tells_windows`.)
#[test]
fn keys_sent_before_upgrading_was_read_are_written_once_in_order_after_an_abort() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let term = script(&older.spawner, t);
    let mut peer = older.request();
    upgrading(&mut c);
    c.type_str(t, "ab");
    c.type_str(t, "c");
    c.send(&enter(t));
    c.send(&ClientMsg::Sync { id: 7 });
    let _state = peer.take_state();
    unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));
    assert!(term.take_written().is_empty(), "input reached the terminal");

    abort(&peer);
    let mut told = false;
    c.wait_for("Synced 7", |_, m| {
        told |= matches!(m, ServerMsg::UpgradeAborted { .. });
        matches!(m, ServerMsg::Synced { id: 7 })
    });
    assert_eq!(term.take_written(), b"abc\r");
    assert!(
        !told,
        "the window heard of the abort before its keys were written"
    );
    let _ = aborted(&mut c);
    c.sync();
    assert!(term.take_written().is_empty(), "written twice");
}

/// A query sent during the upgrade is answered after an abort. (State:
/// `abort_resumes_terminals_and_tells_windows`.)
#[test]
fn a_query_held_during_a_handoff_is_answered_after_an_abort() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    script(&older.spawner, t).output(b"needle");
    c.wait_screen(t, "needle");
    c.wait_until("row starts", |c| c.row_starts.contains_key(&t));
    let at = c.row_starts[&t][0];
    let mut peer = older.request();
    upgrading(&mut c);
    c.send(&ClientMsg::Search {
        term: TerminalId::from(t),
        request: 5,
        query: SearchQuery::new(WireText::cut("needle"), at),
    });
    let _state = peer.take_state();
    unanswered(&mut c, "SearchResult", |m| {
        matches!(m, ServerMsg::SearchResult { .. })
    });

    abort(&peer);
    c.wait_for("SearchResult 5", |_, m| {
        matches!(m, ServerMsg::SearchResult { request: 5, .. })
    });
}

/// A size sent during the upgrade is the terminal's after an abort. (State:
/// `abort_resumes_terminals_and_tells_windows`.)
#[test]
fn a_resize_held_during_a_handoff_applies_after_an_abort() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let term = script(&older.spawner, t);
    let size = || term.shared().with(|s| s.size());
    let mut peer = older.request();
    upgrading(&mut c);
    c.send(&ClientMsg::Resize {
        term: TerminalId::from(t),
        cols: 101,
        rows: 31,
        cell_px: None,
    });
    c.send(&ClientMsg::Sync { id: 3 });
    let _state = peer.take_state();
    unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));
    assert_ne!(size(), (101, 31), "resized during the upgrade");

    abort(&peer);
    c.wait_for("Synced 3", |_, m| matches!(m, ServerMsg::Synced { id: 3 }));
    assert_eq!(size(), (101, 31));
}

/// On success what was held goes: the window relaunches and the terminal gets nothing. (State:
/// `ready_relaunches_every_window_then_releases_and_exits_without_saving`.)
#[test]
fn held_commands_go_when_the_upgrade_succeeds() {
    let mut older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let term = script(&older.spawner, t);
    let mut peer = older.request();
    upgrading(&mut c);
    c.type_str(t, "typed-during");
    let _state = peer.take_state();
    unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));
    peer.send(&Takeover::Ready { kept_layout: true });

    let _ = relaunch(&mut c);
    assert_eq!(peer.recv_msg(), Takeover::Released);
    assert_eq!(
        older.server.wait_result().expect("served"),
        Served::HandedOver
    );
    assert!(term.take_written().is_empty(), "input reached the terminal");
}

/// A window that detaches during the upgrade takes what it sent with it: nothing is written after the abort. One
/// that attached during the upgrade and detaches before it ends is not attached after the abort: no workspace is
/// made for it. (State: `abort_resumes_terminals_and_tells_windows`, with an Overview window to hear the abort,
/// and the late window of `a_window_that_attaches_during_an_upgrade_waits_for_its_end`.)
#[test]
fn a_window_that_leaves_takes_its_held_commands_with_it() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let mut overview = overview_window(&older.server);
    let term = script(&older.spawner, t);
    let mut peer = older.request();
    upgrading(&mut c);
    c.type_str(t, "typed-then-gone");
    c.send(&ClientMsg::Detach);
    let mut late = new_workspace(&older.server);
    late.send(&ClientMsg::Sync { id: 1 });
    late.send(&ClientMsg::Detach);
    // The windows have independent readers. Either Detach can reach the router first.
    c.wait_eof();
    late.wait_eof();
    let _state = peer.take_state();

    abort(&peer);
    let _ = aborted(&mut overview);
    overview.sync();
    assert!(term.take_written().is_empty(), "input reached the terminal");
    assert_eq!(
        older.spawner.specs().len(),
        1,
        "a workspace was made for the window that left"
    );
}

/// Past `HELD_COMMANDS` (64) commands of one window, the rest are dropped: after an abort the first 64 bytes of 65
/// one-byte `Text`s. (State: `abort_resumes_terminals_and_tells_windows`.)
#[test]
fn held_commands_past_the_bound_are_dropped() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let term = script(&older.spawner, t);
    let typed: String = (0..65u8).map(|i| char::from(b'A' + i % 26)).collect();
    let mut peer = older.request();
    upgrading(&mut c);
    for ch in typed.chars() {
        c.type_str(t, &ch.to_string());
    }
    let _state = peer.take_state();
    unanswered(&mut c, "a write", |_| false);

    abort(&peer);
    let _ = aborted(&mut c);
    c.sync();
    assert_eq!(
        String::from_utf8(term.take_written()).expect("UTF-8"),
        typed[..64]
    );
}

/// An abort replays what it held once and keeps nothing: a second upgrade, aborted too, writes nothing more.
/// (State: `abort_resumes_terminals_and_tells_windows`, twice.)
#[test]
fn a_second_handoff_after_an_abort_holds_nothing_from_the_first() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let term = script(&older.spawner, t);
    let mut peer = older.request();
    upgrading(&mut c);
    c.type_str(t, "x");
    let _state = peer.take_state();
    unanswered(&mut c, "a write", |_| false);
    abort(&peer);
    let _ = aborted(&mut c);
    c.sync();

    let mut peer = older.request();
    upgrading(&mut c);
    let _state = peer.take_state();
    abort(&peer);
    let _ = aborted(&mut c);
    c.sync();
    let mut written = term.take_written();
    c.sync();
    written.extend(term.take_written());
    assert_eq!(written, b"x", "the byte, once in all");
}

/// A window on a new workspace whose only terminal runs a launched command, and that terminal.
pub(super) fn launched(server: &TestServer) -> (TestClient, u64) {
    let mut spec = LaunchSpec::default();
    spec.profile = witty_protocol::WireName::cut("Test");
    spec.command = common::args(&["failing-prog"]);
    let mut c = server.connect_with(ClientOptions {
        attach: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        launch: Some(spec),
        ..ClientOptions::default()
    });
    let (t, _) = first_terminal(&mut c);
    (c, t)
}

/// Waits for the notice that `c`'s launched command failed right after starting, then for the shell kept open in
/// its place; the shell's terminal.
fn kept_open(c: &mut TestClient, failed: u64) -> u64 {
    c.wait_until("the quick-exit notice", |c| {
        c.notices.iter().any(|n| n.contains("exited with status 1"))
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 1 && !leaves(&w.tabs[0]).contains(&failed));
    leaves(&ws.tabs[0])[0]
}

/// A program that ends during the upgrade stays listed until the upgrade ends, so the list of terminals the new
/// server takes stays whole: the keeper is not told to close it and nothing starts in its place, though it is a
/// launched command that failed at once, its workspace's only terminal. After an abort it ends as usual: the keeper
/// closes it, Recently closed lists it, and a shell is kept open in its place. (State:
/// `abort_resumes_terminals_and_tells_windows`, its only terminal exiting as it is paused.)
#[test]
fn a_program_that_exits_during_a_handoff_stays_listed_until_it_ends() {
    let older = Older::start(LIVENESS);
    let mut overview = overview_window(&older.server);
    let (mut c, t) = launched(&older.server);
    script(&older.spawner, t).exit_at_the_pause(Some(1));
    let mut peer = older.request();
    upgrading(&mut c);
    // The exit was reported as the terminal paused, before the thread that sends the state part started: this
    // answer comes after it was handled.
    let _state = peer.take_state();
    overview.sync();
    assert_eq!(older.info.closed(), [] as [u64; 0], "closed in the keeper");
    assert_eq!(older.spawner.specs().len(), 1, "a terminal started");
    assert!(
        overview.closed.as_ref().is_none_or(Vec::is_empty),
        "Recently closed lists it during the upgrade"
    );
    unanswered(&mut c, "WindowClosed or a notice", |m| {
        matches!(m, ServerMsg::WindowClosed | ServerMsg::Notice { .. })
    });

    abort(&peer);
    poll_until("the keeper closes it", || older.info.closed() == [t]);
    overview.wait_until("Recently closed lists it", |o| {
        o.closed.as_ref().is_some_and(|s| !s.is_empty())
    });
    let _ = kept_open(&mut c, t);
    assert_eq!(older.spawner.specs().len(), 2, "the kept shell");
}

/// A launched command that fails at once during an upgrade is judged by when it ended, not by when the upgrade
/// ended: after an abort that comes past `quick_exit`, its window is still told and keeps a shell. (State:
/// `a_program_that_exits_during_a_handoff_stays_listed_until_it_ends`, the upgrade outlasting `quick_exit`.)
#[test]
fn a_quick_exit_during_a_handoff_is_timed_from_the_exit_not_the_abort() {
    // The default: launch, request, `Upgrading`, pause and exit all fall well within it on a loaded machine.
    let quick_exit = Duration::from_secs(2);
    let older = Older::start_with(LIVENESS, |cfg| cfg.intervals.quick_exit = quick_exit);
    let (mut c, t) = launched(&older.server);
    script(&older.spawner, t).exit_at_the_pause(Some(1));
    let mut peer = older.request();
    upgrading(&mut c);
    let _state = peer.take_state();
    // The upgrade outlasts `quick_exit`, counted from the launch.
    std::thread::sleep(quick_exit + QUIET);

    abort(&peer);
    let _ = kept_open(&mut c, t);
    assert_eq!(older.spawner.specs().len(), 2, "the kept shell");
}

/// A close held during the upgrade looks at what runs as the abort replays it: a busy terminal's is answered, before
/// the window hears of the abort, and an idle one's closes. (State: `abort_resumes_terminals_and_tells_windows`.)
#[test]
fn a_close_held_during_a_handoff_asks_after_an_abort() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t1, _) = first_terminal(&mut c);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let view = c.wait_workspace(|w| w.tabs.len() == 2);
    let (tab1, tab2) = (view.tabs[0].id, view.tabs[1].id);
    let mut peer = older.request();
    upgrading(&mut c);
    let busy = CloseTarget::Tabs([tab1].into());
    c.send(&ClientMsg::CloseUnlessRunning(busy.clone()));
    let idle = CloseTarget::Tabs([tab2].into());
    c.send(&ClientMsg::CloseUnlessRunning(idle));
    let _state = peer.take_state();
    unanswered(&mut c, "CloseAsks", |m| {
        matches!(m, ServerMsg::CloseAsks { .. })
    });
    // Started while the close waited.
    script(&older.spawner, t1).set_foreground(Some(u32::MAX));

    abort(&peer);
    let asks = ServerMsg::CloseAsks {
        target: busy,
        own: true,
        scratch: false,
    };
    c.wait_for("the answer, before `UpgradeAborted`", |_, m| {
        assert!(!matches!(m, ServerMsg::UpgradeAborted { .. }));
        *m == asks
    });
    let left = c.wait_workspace(|w| w.tabs.len() == 1);
    assert_eq!(left.tabs[0].id, tab1);
    let _ = aborted(&mut c);
}

/// Nothing is saved while the upgrade runs: an exit and a held `CloseTab` queue no save of Recently closed until
/// the abort. (State: `abort_resumes_terminals_and_tells_windows`, with two tabs.)
#[test]
fn nothing_is_saved_while_a_handoff_runs() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t1, _) = first_terminal(&mut c);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let view = c.wait_workspace(|w| w.tabs.len() == 2);
    let tab2 = view.tabs[1].id;
    let mut overview = overview_window(&older.server);
    script(&older.spawner, t1).exit_at_the_pause(Some(0));
    let before = older.session_saves.count();
    let mut peer = older.request();
    upgrading(&mut c);
    let _state = peer.take_state();
    // After the exit was handled (see `a_program_that_exits_during_a_handoff_stays_listed_until_it_ends`).
    overview.sync();
    c.send(&ClientMsg::CloseTab { tab: tab2 });
    c.send(&ClientMsg::Sync { id: 9 });
    unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));
    assert_eq!(
        older.session_saves.count(),
        before,
        "saved during the upgrade"
    );

    abort(&peer);
    poll_until("Recently closed saved", || {
        older.session_saves.count() > before
    });
    let _ = aborted(&mut overview);
}

/// A stop during the upgrade ends it without serving what waited: no tab is placed, nothing held is written and
/// no shell starts, not even one kept open for a launched command that failed at once, and the server ends as a
/// stop does. (State: `a_launch_pending_when_an_upgrade_begins_starts_no
/// _terminal_until_it_ends`.)
#[test]
fn a_stop_during_a_handoff_starts_no_shell_and_writes_no_held_input() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut fake, log) = FakeContext::new(HashMap::new());
    fake.gate_probes = true;
    let gate = fake.gate();
    gate.close();
    let mut older = Older::start_with(LIVENESS, |cfg| {
        cfg.context = Box::new(fake);
        cfg.intervals.placement_wait = LIVENESS * 3;
    });
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let term = script(&older.spawner, t);
    // A launched command that fails at once as the upgrade pauses it, its workspace's only terminal: no shell is
    // kept open in its place on the way out.
    let (_l, failing) = launched(&older.server);
    script(&older.spawner, failing).exit_at_the_pause(Some(1));
    launch_in(&c, dir.path());
    assert!(probed(&log), "the launch never waited for its lookup");
    let _peer = older.request();
    upgrading(&mut c);
    // The lookup's answer reaches the router before this window's next message: the placement waits.
    gate.release();
    c.sync();
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.type_str(t, "typed-during");
    c.send(&ClientMsg::Sync { id: 9 });
    unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));

    older.server.stop();
    assert_eq!(older.server.wait_result().expect("served"), Served::Stopped);
    assert_eq!(older.spawner.specs().len(), 2, "a terminal started");
    assert!(term.take_written().is_empty(), "input reached the terminal");
}
