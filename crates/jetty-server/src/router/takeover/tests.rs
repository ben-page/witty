//! The upgrade's decisions that need no new server: what a window relaunches as, and what is dropped meanwhile.

use jetty_protocol::{ClientMsg, TerminalId};

use super::old::exe_of;
use super::*;

#[test]
fn the_new_client_must_be_a_utf8_path_the_wire_carries() {
    assert_eq!(
        exe_of(b"/opt/jetty/jetty".to_vec()).map(WirePath::into_string),
        Ok("/opt/jetty/jetty".to_owned())
    );
    assert!(exe_of(Vec::new()).is_err(), "empty");
    assert!(exe_of(vec![0xff, 0xfe]).is_err(), "not UTF-8");
    assert!(
        exe_of(vec![b'a'; jetty_protocol::MAX_ARG + 1]).is_err(),
        "over the cap"
    );
}

#[test]
fn only_sync_and_detach_pass_while_a_handoff_runs() {
    let (tx, _rx) = crossbeam_channel::unbounded();
    let mut t = Takeover::new(tx, None, None);
    let text = ClientMsg::Text {
        term: TerminalId(1),
        text: jetty_protocol::WireText::cut("x"),
    };
    assert!(!t.drops(&text), "idle: nothing is dropped");
    for state in [TakeoverState::Paused, TakeoverState::AwaitingReady] {
        t.state = state;
        assert!(t.drops(&text), "{state:?}");
        assert!(t.drops(&ClientMsg::NewTab { cwd_from: None }), "{state:?}");
        assert!(!t.drops(&ClientMsg::Sync { id: 1 }), "{state:?}");
        assert!(!t.drops(&ClientMsg::Detach), "{state:?}");
    }
}

/// The last guard: while a handoff runs, a terminal no command started (a tab placed late, a workspace kept open)
/// is refused as a failed spawn, so nothing runs that the new server would not take over.
#[test]
fn no_terminal_starts_while_a_handoff_runs() {
    use jetty_core::WindowId;
    use jetty_protocol::AttachTo;

    use crate::router::test_support::{self, link};

    let spawner = jetty_pty::testing::ScriptedSpawner::new();
    let mut cfg = test_support::config();
    cfg.spawner = spawner.clone();
    let mut r = test_support::router_of(cfg);
    let w = WindowId::from(1);
    let (l, _guard) = link(w, AttachTo::Default);
    r.attach(l);
    assert_eq!(spawner.specs().len(), 1, "the window's first terminal");
    let ws = r.connections.workspace_of(w).expect("a workspace");
    r.takeover.state = TakeoverState::Paused;
    let fx = r.model.new_tab(ws, None);
    r.apply(fx);
    assert_eq!(
        spawner.specs().len(),
        1,
        "a terminal started during the handoff"
    );
    assert_eq!(
        r.model.workspace(ws).map(|wk| wk.tabs.len()),
        Some(1),
        "the refused tab stays"
    );
}

/// A re-run that comes due while a handoff runs waits for its end: typed during the handoff it could still wait in
/// the writer when the old server exits, and be cut off. After an abort it is typed, once.
#[test]
fn a_rerun_is_not_typed_while_a_handoff_runs() {
    use jetty_core::{SessionId, SessionRecord, SessionStore, StoreError, UnixSeconds, WindowId};
    use jetty_protocol::AttachTo;

    use crate::router::test_support::{RouterHarness, config};

    const LAST: &str = "echo RERUN-42";
    struct Preloaded;
    impl SessionStore for Preloaded {
        fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
            Ok(vec![SessionRecord {
                id: SessionId::from(1),
                cwd: None,
                title: "bash".into(),
                closed_at_unix: UnixSeconds(1),
                last_command: Some(LAST.to_owned()),
                agent: None,
                profile: None,
            }])
        }
        fn save(&self, _: &[SessionRecord]) -> Result<(), StoreError> {
            Ok(())
        }
    }

    let mut cfg = config();
    cfg.store = Box::new(Preloaded);
    let mut h = RouterHarness::new(cfg);
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let before = h.r.connections.terms_of(WindowId::from(1)).clone();
    h.from(
        1,
        ClientMsg::ReopenClosed {
            session: SessionId::from(1).into(),
            rerun: true,
            launch: None,
        },
        RouterHarness::at(0),
    );
    let t =
        *h.r.connections
            .terms_of(WindowId::from(1))
            .iter()
            .find(|t| !before.contains(t))
            .expect("the reopened terminal");
    let shell = h.terminal(t);
    // The prompt, with no bracketed paste: the re-run waits `editor_fallback` for the line editor.
    shell.output(b"\x1b]133;A\x07$ ");
    h.tick(RouterHarness::at(1));
    assert!(shell.take_written().is_empty(), "typed before its time");

    h.r.takeover.state = TakeoverState::Paused;
    let i = h.r.intervals;
    let past = u64::try_from((i.editor_fallback + i.editor_poll).as_millis()).expect("in range");
    h.tick(RouterHarness::at(1 + past));
    h.tick(RouterHarness::at(1 + 2 * past));
    assert!(
        shell.take_written().is_empty(),
        "typed while the handoff ran"
    );

    h.r.takeover.state = TakeoverState::Idle;
    h.tick(RouterHarness::at(1 + 3 * past));
    let typed = String::from_utf8(shell.take_written()).expect("UTF-8");
    assert_eq!(typed.matches(LAST).count(), 1, "{typed:?}");
}

/// A re-run that is due while a handoff runs does not make the router wake at once and spin until the handoff ends:
/// the router waits for its next real deadline. After an abort the re-run is due again.
#[test]
fn a_due_rerun_does_not_pull_the_wake_into_the_past_while_a_handoff_runs() {
    use jetty_core::{SessionId, SessionRecord, SessionStore, StoreError, UnixSeconds, WindowId};
    use jetty_protocol::AttachTo;

    use crate::router::test_support::{RouterHarness, config};

    const LAST: &str = "echo RERUN-42";
    struct Preloaded;
    impl SessionStore for Preloaded {
        fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
            Ok(vec![SessionRecord {
                id: SessionId::from(1),
                cwd: None,
                title: "bash".into(),
                closed_at_unix: UnixSeconds(1),
                last_command: Some(LAST.to_owned()),
                agent: None,
                profile: None,
            }])
        }
        fn save(&self, _: &[SessionRecord]) -> Result<(), StoreError> {
            Ok(())
        }
    }

    let mut cfg = config();
    cfg.store = Box::new(Preloaded);
    let mut h = RouterHarness::new(cfg);
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let before = h.r.connections.terms_of(WindowId::from(1)).clone();
    h.from(
        1,
        ClientMsg::ReopenClosed {
            session: SessionId::from(1).into(),
            rerun: true,
            launch: None,
        },
        RouterHarness::at(0),
    );
    let t =
        *h.r.connections
            .terms_of(WindowId::from(1))
            .iter()
            .find(|t| !before.contains(t))
            .expect("the reopened terminal");
    let shell = h.terminal(t);
    // The prompt, with no bracketed paste: the re-run waits `editor_fallback` for the line editor.
    shell.output(b"\x1b]133;A\x07$ ");
    h.tick(RouterHarness::at(1));
    assert!(shell.take_written().is_empty(), "typed before its time");

    let far_poll = h.next_poll;
    let due = RouterHarness::at(1 + ms(h.r.intervals.editor_fallback) + 1);
    h.r.now = due;
    assert!(h.r.next_wake(far_poll) <= due.at, "the re-run is due");

    h.r.takeover.state = TakeoverState::Paused;
    // The reopen left a layout save pending: its deadline, in the future, is the only thing the router waits for.
    let save = h.r.layouts.deadline().expect("a layout save pending");
    assert!(save > due.at, "the save is not yet due");
    assert_eq!(
        h.r.next_wake(far_poll),
        save.min(far_poll),
        "the router waits"
    );

    h.r.takeover.state = TakeoverState::Idle;
    assert!(h.r.next_wake(far_poll) <= due.at, "due again after the end");
}

/// `d` as the milliseconds `RouterHarness::at` takes.
fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("an interval in range")
}

/// The bound restarts once the state part is sent: the new server has `takeover_wait` from then to say `Ready`, even
/// past the first stage's bound; when it passes, the upgrade aborts, the channel is shut down and every window told.
#[test]
fn the_bound_restarts_when_the_state_part_is_sent_and_passing_it_aborts() {
    use jetty_protocol::{AttachTo, ServerMsg};

    use crate::router::test_support::{RouterHarness, config};

    let mut h = RouterHarness::new(config());
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let _ = h.sent(1);
    let wait = ms(h.r.intervals.takeover_wait);
    // A handoff begun at 0 whose thread waits on the channel: what `begin_takeover` leaves.
    let (ours, theirs) = jetty_platform::seq_pair().expect("a channel");
    let (release, _release_rx) = crossbeam_channel::bounded(1);
    let (_released_tx, released) = crossbeam_channel::bounded(1);
    h.r.takeover.last_id = 1;
    h.r.takeover.current = Some(Handoff {
        id: 1,
        exe: WirePath::new("/opt/jetty/jetty".to_owned()).expect("within the cap"),
        channel: Arc::new(ours),
        deadline: RouterHarness::at(wait).at,
        paused: Vec::new(),
        thread: peer::Thread { release, released },
    });
    h.r.takeover.state = TakeoverState::Paused;

    let sent = wait - 1;
    h.msg(
        RouterMsg::Takeover(TakeoverMsg::Peer {
            id: 1,
            event: PeerEvent::StateSent,
        }),
        RouterHarness::at(sent),
    );
    h.tick(RouterHarness::at(sent + wait - 1));
    assert_eq!(
        h.r.takeover.state,
        TakeoverState::AwaitingReady,
        "aborted early"
    );
    assert!(
        !h.sent(1)
            .iter()
            .any(|m| matches!(m, ServerMsg::UpgradeAborted { .. })),
        "the window was told before the bound passed"
    );

    h.tick(RouterHarness::at(sent + wait));
    assert_eq!(h.r.takeover.state, TakeoverState::Idle, "not aborted");
    let told = h.sent(1);
    assert!(
        told.iter().any(|m| matches!(
            m,
            ServerMsg::UpgradeAborted { text } if text.as_str().contains("did not answer")
        )),
        "{told:?}"
    );
    let mut byte = [0u8; 1];
    assert_eq!(
        jetty_platform::recv_with_fds(&theirs, &mut byte, 0)
            .map(|(n, _)| n)
            .ok(),
        Some(0),
        "the channel was not shut down"
    );
}

/// A tab whose placement falls due while a handoff runs waits for its end: placed then, the new server would not
/// take its terminal over. Once the handoff is over, it is placed in the next turn.
#[test]
fn a_placement_due_while_a_handoff_runs_waits_for_its_end() {
    use jetty_core::{ContextService, ContextSink, ContextSpawner, WindowId};
    use jetty_protocol::{AttachTo, ClientPrefs, LaunchCwd, LaunchPlace, LaunchSpec};

    use crate::router::test_support::{RouterHarness, config};

    /// A context service that answers no lookup.
    struct Unanswered;
    impl ContextSpawner for Unanswered {
        fn start(self: Box<Self>, _sink: Arc<dyn ContextSink>) -> Box<dyn ContextService> {
            self
        }
    }
    impl ContextService for Unanswered {
        fn locate(&self, _key: jetty_core::ContextKey, _cwd: String) {}
        fn refresh(&self, _terminal: jetty_core::TerminalId) {}
        fn forget(&self, _terminal: jetty_core::TerminalId) {}
    }

    let mut cfg = config();
    cfg.context = Box::new(Unanswered);
    let mut h = RouterHarness::new(cfg);
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let ws =
        h.r.connections
            .workspace_of(WindowId::from(1))
            .expect("a workspace");
    let tabs = |h: &RouterHarness| h.r.model.workspace(ws).map_or(0, |wk| wk.tabs.len());
    let mut prefs = ClientPrefs::default();
    prefs.auto_workspace_per_repo = true;
    h.from(1, ClientMsg::SetPrefs(prefs), RouterHarness::at(0));
    let mut spec = LaunchSpec::default();
    spec.cwd = LaunchCwd::Path(WirePath::new("/repo/b".to_owned()).expect("within the cap"));
    h.from(
        1,
        ClientMsg::Launch {
            spec,
            place: LaunchPlace::NewTab,
        },
        RouterHarness::at(0),
    );
    assert_eq!(tabs(&h), 1, "placed before its lookup or its wait ended");
    let specs = h.specs().len();

    h.r.takeover.state = TakeoverState::Paused;
    let wait = ms(h.r.intervals.placement_wait);
    h.tick(RouterHarness::at(wait));
    h.tick(RouterHarness::at(2 * wait));
    assert_eq!(tabs(&h), 1, "placed while the handoff ran");
    assert_eq!(
        h.specs().len(),
        specs,
        "a terminal started while the handoff ran"
    );

    h.r.takeover.state = TakeoverState::Idle;
    h.tick(RouterHarness::at(2 * wait + 1));
    assert_eq!(tabs(&h), 2, "not placed once the handoff ended");
}
