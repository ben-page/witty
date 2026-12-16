//! The placement wait at a fake `now`: a new tab whose repo lookup goes
//! unanswered is placed in its window's workspace when the wait ends, not
//! before. Moved from `tests/auto_workspace.rs`, where it timed a real
//! fallback against a copy of the wait.

use std::time::Duration;

use jetty_core::{ContextFolder, WindowId, WorkspaceId};
use jetty_protocol::{
    AttachTo, ClientMsg, ClientPrefs, LaunchCwd, LaunchPlace, LaunchSpec, ServerMsg,
    WindowModeView, WirePath,
};

use crate::router::test_support::{ContextCalls, RouterHarness, config, recording_context};

/// `d` as the milliseconds [`RouterHarness::at`] takes.
fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("an interval in range")
}

/// How many tabs workspace `ws` holds.
fn tab_count(h: &RouterHarness, ws: WorkspaceId) -> usize {
    h.r.model.workspace(ws).map_or(0, |wk| wk.tabs.len())
}

/// Window 1, in window mode with auto workspace per repo on, asked for a new tab in `/repo/b` and the lookup is
/// unanswered: the harness, what the context service recorded, and window 1's workspace. The status and busy polls
/// are an hour away, and what window 1 was sent so far is taken.
fn waiting() -> (RouterHarness, ContextCalls, WorkspaceId) {
    let mut cfg = config();
    let calls = recording_context(&mut cfg);
    let mut h = RouterHarness::new(cfg);
    h.next_poll = RouterHarness::at(3_600_000).at;
    h.attach(1, AttachTo::Default);
    let ws = h.r.connections.workspace_of(1.into()).expect("a window");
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
    (h, calls, ws)
}

#[test]
fn placement_falls_back_after_the_wait() {
    let (mut h, calls, ws) = waiting();
    let w = WindowId::from(1);
    assert_eq!(
        calls.probes(),
        [ContextFolder::as_given("/repo/b".to_owned())],
        "the folder is probed once"
    );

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

/// The router sleeps until the wait ends, not until the next poll.
#[test]
fn the_router_wakes_for_a_waiting_placement() {
    let (h, _, _) = waiting();
    let wait = RouterHarness::at(ms(h.r.intervals.placement_wait));
    assert!(h.next_poll > wait.at, "the poll is not an hour away");
    assert_eq!(h.r.next_wake(h.next_poll), wait.at);
}
