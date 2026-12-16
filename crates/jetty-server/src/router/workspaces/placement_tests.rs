//! The placement wait at a fake `now`: a new tab whose repo lookup goes
//! unanswered is placed in its window's workspace when the wait ends, not
//! before. Moved from `tests/auto_workspace.rs`, where it timed a real
//! fallback against a copy of the wait.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use jetty_core::{
    ContextFolder, ContextKey, ContextService, ContextSink, ContextSpawner, TerminalId, WindowId,
    WorkspaceId,
};
use jetty_protocol::{
    AttachTo, ClientMsg, ClientPrefs, LaunchCwd, LaunchPlace, LaunchSpec, ServerMsg,
    WindowModeView, WirePath,
};

use crate::router::test_support::{RouterHarness, config};

/// Every `locate` a [`Lookups`] service was asked, as `(key, folder)`.
type Asked = Arc<Mutex<Vec<(ContextKey, String)>>>;

/// A context service that records every lookup and answers none.
struct Lookups(Asked);

impl ContextSpawner for Lookups {
    fn start(self: Box<Self>, _sink: Arc<dyn ContextSink>) -> Box<dyn ContextService> {
        self
    }
}

impl ContextService for Lookups {
    fn locate(&self, key: ContextKey, folder: ContextFolder) {
        let asked = (key, folder.logical);
        self.0.lock().expect("lookups").push(asked);
    }
    fn refresh(&self, _terminal: TerminalId) {}
    fn forget(&self, _terminal: TerminalId) {}
}

/// `d` as the milliseconds [`RouterHarness::at`] takes.
fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("an interval in range")
}

/// How many tabs workspace `ws` holds.
fn tab_count(h: &RouterHarness, ws: WorkspaceId) -> usize {
    h.r.model.workspace(ws).map_or(0, |wk| wk.tabs.len())
}

#[test]
fn placement_falls_back_after_the_wait() {
    let asked = Asked::default();
    let mut cfg = config();
    cfg.context = Box::new(Lookups(Arc::clone(&asked)));
    let mut h = RouterHarness::new(cfg);
    // The status and busy polls stay out of these turns.
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let w = WindowId::from(1);
    let ws = h.r.connections.workspace_of(w).expect("a window");
    let mut prefs = ClientPrefs::default();
    prefs.window_mode = WindowModeView::Window;
    prefs.auto_workspace_per_repo = true;
    h.from(1, ClientMsg::SetPrefs(prefs), RouterHarness::at(0));
    let _ = h.sent(1);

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
    let probed = asked
        .lock()
        .expect("lookups")
        .iter()
        .any(|(key, cwd)| matches!(key, ContextKey::Probe(_)) && cwd == "/repo/b");
    assert!(probed, "no probe for the folder: {:?}", asked.lock());

    let wait = ms(h.r.intervals.placement_wait);
    h.tick(RouterHarness::at(wait - 1));
    assert_eq!(tab_count(&h, ws), 1, "placed before the wait ended");
    h.tick(RouterHarness::at(wait));
    assert_eq!(tab_count(&h, ws), 2, "not placed when the wait ended");
    assert_eq!(
        h.r.connections.workspace_of(w).expect("a window"),
        ws,
        "the window moved"
    );
    let sent = h.sent(1);
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ServerMsg::OpenWindow { .. })),
        "{sent:?}"
    );
}
