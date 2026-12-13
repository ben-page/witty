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
