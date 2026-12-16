//! Auto workspace per repo end to end, with a fake context service mapping
//! two folders to repos `a` and `b`: a new or reopened tab goes to its
//! repo's workspace, waiting `Intervals::placement_wait` at most for the
//! lookup. On scripted terminals: when the placement wait ends is a router
//! unit test (`router/workspaces/placement_tests.rs`,
//! `placement_falls_back_after_the_wait`). What a workspace does with the
//! repo of a terminal in it is `auto_workspace.rs`.

#![allow(clippy::expect_used)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]
mod common;

use common::auto_workspace::{
    adopted_window, entry, launch_tab_in, repo_id, repo_of, rig, settle, split_in, wait_entry,
};
use common::{Call, ClientOptions, LIVENESS, TestClient, leaves, osc7_report, script};
use jetty_core::ContextKey;
use jetty_protocol::{
    AttachTo, ClientMsg, LaunchCwd, LaunchPlace, LaunchSpec, TerminalId, WindowModeView,
    WorkspaceId,
};

/// Asks for a new tab in terminal `t`'s folder.
fn launch_tab_from(c: &TestClient, t: u64) {
    let mut spec = LaunchSpec::default();
    spec.cwd = LaunchCwd::FromTerminal(TerminalId::from(t));
    c.send(&ClientMsg::Launch {
        spec,
        place: LaunchPlace::NewTab,
    });
}

#[test]
fn new_tab_in_the_same_repo_stays() {
    let rig = rig(true);
    let (mut c, _t, view) = adopted_window(&rig, WindowModeView::Switcher);
    launch_tab_in(&c, &rig.a);
    let after = c.wait_workspace(|w| w.tabs.len() == 2);
    assert_eq!(after.id, view.id);
    settle(&mut c);
    assert_eq!(
        c.workspaces.as_ref().map(Vec::len),
        Some(1),
        "no new workspace"
    );
    assert!(c.opened.is_empty() && c.notices.is_empty());
}

#[test]
fn new_tab_in_another_repo_goes_to_that_repos_workspace() {
    let rig = rig(true);
    let (mut c, _t, view) = adopted_window(&rig, WindowModeView::Switcher);
    launch_tab_in(&c, &rig.b);
    let b = c.wait_workspace(|w| w.name == "b");
    assert_ne!(b.id, view.id);
    assert_eq!(b.tabs.len(), 1);
    assert_eq!(b.repo.as_deref(), Some(repo_id(&rig.b).as_str()));
    let placed = leaves(&b.tabs[0])[0];
    assert_eq!(repo_of(&b, placed), Some(repo_id(&rig.b)));
    wait_entry(&mut c, view.id, |s| {
        !s.shown && s.tabs == 1 && s.name == "a"
    });
    wait_entry(&mut c, b.id, |s| s.shown && s.tabs == 1);
    assert!(c.opened.is_empty(), "no OpenWindow: {:?}", c.opened);
}

#[test]
fn new_tab_in_a_terminals_folder_with_known_context_is_placed_at_once() {
    // Probes go unanswered: only the source terminal's known context can
    // send the tab to `b`'s workspace.
    // A split keeps `t` from being alone, so its workspace stays `a`'s
    // rather than following it into `b`.
    let rig = rig(false);
    let (mut c, t, view) = adopted_window(&rig, WindowModeView::Switcher);
    split_in(&mut c, t, &rig.a);
    let b_repo = repo_id(&rig.b);
    script(&rig.spawner, t).output(&osc7_report(&rig.b));
    c.wait_workspace(|w| repo_of(w, t).as_deref() == Some(b_repo.as_str()));

    launch_tab_from(&c, t);
    let b = c.wait_workspace(|w| w.name == "b");
    assert_ne!(b.id, view.id);
    assert_eq!(b.tabs.len(), 1);
    let probed = rig
        .log
        .calls()
        .iter()
        .any(|call| matches!(call, Call::Locate(ContextKey::Probe(_), _)));
    assert!(!probed, "asked for a probe: {:?}", rig.log.calls());
}

/// The source terminal has left `a` for `b`, and no answer for `b` came yet: the context it still has is `a`'s, so the
/// tab's folder is probed. The same whether the shell reports the move or only the OS knows it.
#[test]
fn a_new_tab_is_not_placed_by_the_folder_its_terminal_left() {
    for reported in [true, false] {
        let rig = rig(true);
        let (mut c, t, view) = adopted_window(&rig, WindowModeView::Switcher);
        split_in(&mut c, t, &rig.a);
        rig.gate.close();
        if reported {
            script(&rig.spawner, t).output(&osc7_report(&rig.b));
        } else {
            script(&rig.spawner, t).set_cwd(Some(rig.b.clone()));
        }
        launch_tab_from(&c, t);
        let b = c.wait_workspace(|w| w.id != view.id && !w.tabs.is_empty());
        assert_eq!(b.name, "b", "reported: {reported}");
        assert_eq!(b.tabs.len(), 1);
    }
}

/// As above with the probe unanswered too: the tab waits, then goes to the window's workspace, and nothing moves.
#[test]
fn a_new_tab_from_a_terminal_that_moved_falls_back_after_the_wait() {
    let rig = rig(false);
    let (mut c, t, view) = adopted_window(&rig, WindowModeView::Switcher);
    split_in(&mut c, t, &rig.a);
    rig.gate.close();
    script(&rig.spawner, t).output(&osc7_report(&rig.b));
    launch_tab_from(&c, t);
    let after = c.wait_workspace(|w| w.tabs.len() == 2);
    assert_eq!(after.id, view.id);
    let probed = rig
        .log
        .calls()
        .iter()
        .any(|call| matches!(call, Call::Locate(ContextKey::Probe(_), p) if *p == rig.b));
    assert!(probed, "not probed: {:?}", rig.log.calls());
    settle(&mut c);
    assert_eq!(c.workspace.as_ref().map(|w| w.id), Some(view.id), "a jump");
    assert_eq!(
        c.workspaces.as_ref().map(Vec::len),
        Some(1),
        "no new workspace"
    );
    assert!(c.opened.is_empty() && c.notices.is_empty());
}

#[test]
fn new_tab_in_window_mode_opens_a_window_for_a_new_repo_workspace() {
    let rig = rig(true);
    let (mut c, _t, view) = adopted_window(&rig, WindowModeView::Window);
    launch_tab_in(&c, &rig.b);
    c.wait_until("OpenWindow", |c| !c.opened.is_empty());
    assert_eq!(c.opened.len(), 1);
    let new = WorkspaceId::from(c.opened[0]);
    assert_ne!(new, view.id);
    let listed = entry(&c, new).expect("the new workspace is listed first");
    assert_eq!(listed.name, "b");
    assert_eq!(listed.repo.as_deref(), Some(repo_id(&rig.b).as_str()));
    assert!(!listed.shown);
    assert_eq!(listed.tabs, 1);
    settle(&mut c);
    assert_eq!(c.workspace.as_ref().map(|w| w.tabs.len()), Some(1));
}

#[test]
fn new_tab_outside_any_repo_stays_in_the_current_workspace() {
    let rig = rig(true);
    let (mut c, _t, view) = adopted_window(&rig, WindowModeView::Switcher);
    launch_tab_in(&c, &rig.c);
    let after = c.wait_workspace(|w| w.tabs.len() == 2);
    assert_eq!(after.id, view.id);
    settle(&mut c);
    assert_eq!(
        c.workspaces.as_ref().map(Vec::len),
        Some(1),
        "no new workspace"
    );
    assert!(c.opened.is_empty() && c.notices.is_empty());
}

#[test]
fn fallback_placement_does_not_pull_the_window_back() {
    // The window shows another workspace when the wait ends: the tab goes
    // to the workspace it was asked from, and the window stays where it is.
    let rig = rig(false);
    let (mut c, _t, view) = adopted_window(&rig, WindowModeView::Switcher);
    launch_tab_in(&c, &rig.b);
    c.send(&ClientMsg::SwitchWorkspace {
        to: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        launch: None,
    });
    let other = c.wait_workspace(|w| w.id != view.id && !w.tabs.is_empty());
    // A pull back would be queued with the list that names the placed tab.
    wait_entry(&mut c, view.id, |s| !s.shown && s.tabs == 2);
    settle(&mut c);
    assert_eq!(
        c.workspace.as_ref().map(|w| w.id),
        Some(other.id),
        "pulled back"
    );
    assert!(c.opened.is_empty() && c.notices.is_empty());
}

#[test]
fn placement_after_the_window_left_still_creates_the_tab() {
    let rig = rig(false);
    let (mut c, _t, view) = adopted_window(&rig, WindowModeView::Window);
    launch_tab_in(&c, &rig.b);
    c.send(&ClientMsg::Detach);
    c.wait_eof();
    // The placed tab's terminal is located once it starts: with no window
    // attached, only the placement wait can start it.
    let b = rig.b.clone();
    assert!(
        rig.log.wait_for(
            |calls| calls
                .iter()
                .any(|call| matches!(call, Call::Locate(ContextKey::Terminal(_), p) if *p == b)),
            LIVENESS,
        ),
        "the tab was never created: {:?}",
        rig.log.calls()
    );
    let mut d = rig.server.connect_with(ClientOptions {
        attach: AttachTo::Workspace(view.id),
        ..ClientOptions::default()
    });
    let after = d.wait_workspace(|w| w.id == view.id);
    assert_eq!(after.tabs.len(), 2, "{after:?}");
}

#[test]
fn reopened_session_is_placed_by_repo() {
    let rig = rig(true);
    let (mut c, _t, a_view) = adopted_window(&rig, WindowModeView::Switcher);
    launch_tab_in(&c, &rig.b);
    let b_view = c.wait_workspace(|w| w.name == "b");
    launch_tab_in(&c, &rig.b);
    let two = c.wait_workspace(|w| w.id == b_view.id && w.tabs.len() == 2);
    let closing = leaves(&two.tabs[1])[0];
    c.send(&ClientMsg::CloseTerminal {
        term: TerminalId::from(closing),
    });
    let b_dir = rig.b.clone();
    c.wait_until("the closed session", |c| {
        c.closed
            .as_ref()
            .is_some_and(|s| s.first().is_some_and(|r| r.cwd.as_deref() == Some(&b_dir)))
    });
    let session = c.closed.as_ref().expect("closed")[0].id;
    c.send(&ClientMsg::SwitchWorkspace {
        to: AttachTo::Workspace(a_view.id),
        launch: None,
    });
    c.wait_workspace(|w| w.id == a_view.id);

    c.send(&ClientMsg::ReopenClosed {
        session,
        rerun: false,
        launch: None,
    });
    let back = c.wait_workspace(|w| w.id == b_view.id);
    assert_eq!(back.tabs.len(), 2, "{back:?}");
    wait_entry(&mut c, a_view.id, |s| !s.shown && s.tabs == 1);
}
