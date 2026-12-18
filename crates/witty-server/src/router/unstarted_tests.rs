//! A new terminal that never started leaves no session (#577; one reopened or restored keeps its own, see
//! `failed_start_tests`): one refused during an upgrade, and one whose program could not start, are dropped from the
//! model without a record in Recently closed and without a kill.

use std::sync::Arc;

use witty_core::{SplitDir, TerminalId, WindowId};
use witty_protocol::{AttachTo, ServerMsg};
use witty_pty::testing::ScriptedSpawner;
use witty_term::ports::{
    AdoptSpec, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

use crate::client::Outgoing;
use crate::router::Router;
use crate::router::test_support::{self, link, memory_link};

/// A router with one window, attached, its first terminal, and the link guard that keeps the window's session open.
fn attached(
    spawner: Arc<dyn TerminalSpawner>,
) -> (Router, witty_core::WorkspaceId, TerminalId, impl Sized) {
    let mut cfg = test_support::config();
    cfg.spawner = spawner;
    let mut r = test_support::router_of(cfg);
    let w = WindowId::from(1);
    let (l, guard) = link(w, AttachTo::Default);
    r.attach(l);
    let ws = r.connections.workspace_of(w).expect("a workspace");
    let first = first_of(&r, ws);
    (r, ws, first, guard)
}

fn first_of(r: &Router, ws: witty_core::WorkspaceId) -> TerminalId {
    r.model.workspace(ws).expect("the workspace").tabs[0].terminals()[0]
}

#[test]
fn a_start_refused_during_an_upgrade_leaves_no_session() {
    let spawner = ScriptedSpawner::new();
    let (mut r, ws, first, _guard) = attached(spawner.clone());
    r.takeover.set_paused();
    let fx = r.model.new_tab(ws, None);
    r.apply(fx);
    assert_eq!(spawner.specs().len(), 1, "a terminal started");
    assert_eq!(
        r.model.workspace(ws).map(|wk| wk.tabs.len()),
        Some(1),
        "the refused tab stays"
    );
    assert!(r.model.recently_closed().is_empty(), "a session was kept");
    let script = spawner.terminal(first).expect("the first terminal");
    assert_eq!(script.kills(), 0, "the first terminal was killed");
}

/// A refused `split` leaves the target's tab as it was, and nothing is recorded.
#[test]
fn a_split_refused_during_an_upgrade_leaves_the_tab_as_it_was() {
    let spawner = ScriptedSpawner::new();
    let (mut r, ws, first, _guard) = attached(spawner.clone());
    r.takeover.set_paused();
    let fx = r.model.split(ws, first, SplitDir::Right, None);
    r.apply(fx);
    assert_eq!(spawner.specs().len(), 1, "a terminal started");
    let tab = &r.model.workspace(ws).expect("the workspace").tabs[0];
    assert_eq!(tab.terminals(), [first]);
    assert!(r.model.recently_closed().is_empty(), "a session was kept");
}

/// The guard holds only while the handoff runs.
#[test]
fn a_tab_starts_again_after_an_abort() {
    let spawner = ScriptedSpawner::new();
    let (mut r, ws, _, _guard) = attached(spawner.clone());
    r.takeover.set_paused();
    assert!(r.takeover.is_active());
    r.abort_takeover("a test");
    assert!(!r.takeover.is_active());
    let fx = r.model.new_tab(ws, None);
    r.apply(fx);
    assert_eq!(spawner.specs().len(), 2, "no terminal started after abort");
    assert_eq!(r.model.workspace(ws).map(|wk| wk.tabs.len()), Some(2));
}

/// Starts the first terminal through a [`ScriptedSpawner`] and refuses every start after it.
struct FirstOnly {
    inner: Arc<ScriptedSpawner>,
    started: std::sync::atomic::AtomicBool,
}

impl TerminalSpawner for FirstOnly {
    fn spawn(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        if self.started.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err(PtyError::Pty {
                id,
                op: "spawn",
                message: "refused".into(),
            });
        }
        self.inner.spawn(id, spec, sink)
    }

    fn adopt(
        &self,
        id: TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.inner.adopt(id, spec, sink)
    }
}

#[test]
fn a_failed_start_records_no_session_and_tells_the_windows() {
    let spawner = Arc::new(FirstOnly {
        inner: ScriptedSpawner::new(),
        started: std::sync::atomic::AtomicBool::new(false),
    });
    let mut cfg = test_support::config();
    cfg.spawner = spawner;
    cfg.settings.fallback_shells = Vec::new();
    let mut r = test_support::router_of(cfg);
    let w = WindowId::from(1);
    let (l, inbox) = memory_link(
        w,
        AttachTo::Default,
        crate::QueueBudget::default(),
        Arc::default(),
    );
    r.attach(l);
    let ws = r.connections.workspace_of(w).expect("a workspace");
    while inbox.rx.try_recv().is_ok() {}
    let fx = r.model.new_tab(ws, None);
    r.apply(fx);
    let mut noticed = false;
    while let Ok(o) = inbox.rx.try_recv() {
        noticed |= matches!(
            o,
            Outgoing::Msg(ServerMsg::Notice { ref text }) if text.as_str().contains("Could not start a terminal")
        );
    }
    assert!(noticed, "no notice");
    assert_eq!(
        r.model.workspace(ws).map(|wk| wk.tabs.len()),
        Some(1),
        "the failed tab stays"
    );
    assert!(r.model.recently_closed().is_empty(), "a session was kept");
}

#[test]
fn first_only_terminal_contract() {
    let spawner = FirstOnly {
        inner: ScriptedSpawner::new(),
        started: std::sync::atomic::AtomicBool::new(false),
    };
    witty_pty::testing::conformance::spawner(&spawner, Some(&spawner.inner));
}
