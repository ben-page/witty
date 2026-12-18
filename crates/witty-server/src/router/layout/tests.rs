//! A terminal refused because its workspace is full (#368): the notice, who gets it, and what does not happen.

use witty_core::{Effect, MAX_WORKSPACE_TERMINALS, WindowId, WorkspaceId};
use witty_protocol::{AttachTo, ClientMsg, ServerMsg, WorkspaceTarget};

use super::full_notice;
use crate::router::test_support::{self, RouterHarness};

fn w(n: u64) -> WindowId {
    WindowId::from(n)
}

/// The notice for `ws`, as the router words it.
fn notice_of(h: &RouterHarness, ws: WorkspaceId) -> ServerMsg {
    let name = &h.r.model.workspace(ws).expect("a live workspace").name;
    ServerMsg::notice(full_notice(name))
}

/// Fills `ws` to the cap in the model alone, a one-terminal tab at a time: the effects are dropped, so nothing
/// starts.
fn fill(h: &mut RouterHarness, ws: WorkspaceId) {
    while h.r.model.room(ws) > 0 {
        let _ = h.r.model.new_tab(ws, None);
    }
}

#[test]
fn the_notice_names_the_workspace_and_the_cap() {
    assert_eq!(
        full_notice("brave-otter"),
        "Workspace “brave-otter” is full: it holds 1,024 terminals, the most a workspace can."
    );
}

#[test]
fn a_new_tab_in_a_full_workspace_is_refused_with_a_notice() {
    let mut h = RouterHarness::new(test_support::config());
    h.attach(1, AttachTo::Default);
    let ws = h.r.connections.workspace_of(w(1)).expect("window 1's");
    fill(&mut h, ws);
    assert_eq!(
        h.r.model.workspace(ws).unwrap().terminals().len(),
        MAX_WORKSPACE_TERMINALS
    );
    let started = h.specs().len();
    let _ = h.sent(1);
    let now = h.r.now;

    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    let sent = h.sent(1);
    assert!(sent.contains(&notice_of(&h, ws)), "{sent:?}");
    assert_eq!(h.specs().len(), started, "nothing started");
    assert_eq!(h.r.model.room(ws), 0);
}

#[test]
fn a_full_detached_workspace_tells_every_window() {
    let mut h = RouterHarness::new(test_support::config());
    h.attach(1, AttachTo::Default);
    h.attach(
        2,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let a = h.r.connections.workspace_of(w(1)).expect("window 1's");
    let now = h.r.now;
    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    let tab = h.r.model.workspace(a).unwrap().tabs[1].id;
    let detached =
        h.r.model
            .move_tab_to(a, tab, witty_core::WorkspaceDest::New, now.unix)
            .expect("moved")
            .0;
    let _ = (h.sent(1), h.sent(2));

    h.r.apply(vec![Effect::WorkspaceFull(detached)]);
    let notice = notice_of(&h, detached);
    for n in [1, 2] {
        let sent = h.sent(n);
        assert!(sent.contains(&notice), "window {n}: {sent:?}");
    }
}

#[test]
fn a_tab_moved_into_a_full_workspace_leaves_the_window_where_it_is() {
    let mut h = RouterHarness::new(test_support::config());
    h.attach(1, AttachTo::Default);
    let a = h.r.connections.workspace_of(w(1)).expect("window 1's");
    let now = h.r.now;
    for _ in 0..2 {
        h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    }
    // The last tab goes to a new detached workspace, which is then filled.
    let tabs: Vec<_> =
        h.r.model
            .workspace(a)
            .unwrap()
            .tabs
            .iter()
            .map(|t| t.id)
            .collect();
    h.from(
        1,
        ClientMsg::MoveTabToWorkspace {
            tab: tabs[2].into(),
            to: WorkspaceTarget::New,
        },
        now,
    );
    let full = h.r.model.workspace_of_tab(tabs[2]).expect("moved");
    assert_ne!(full, a);
    fill(&mut h, full);
    let _ = h.sent(1);
    let before = h.r.model.workspace(a).unwrap().clone();

    h.from(
        1,
        ClientMsg::MoveTabToWorkspace {
            tab: tabs[1].into(),
            to: WorkspaceTarget::Existing(full.into()),
        },
        now,
    );
    let sent = h.sent(1);
    assert!(sent.contains(&notice_of(&h, full)), "{sent:?}");
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ServerMsg::OpenWindow { .. })),
        "{sent:?}"
    );
    assert_eq!(h.r.connections.workspace_of(w(1)), Some(a));
    assert_eq!(h.r.model.workspace(a), Some(&before), "nothing moved");
}

#[test]
fn the_git_tab_limit_names_its_own_resource() {
    let mut h = RouterHarness::new(test_support::config());
    h.attach(1, AttachTo::Default);
    let ws = h.r.connections.workspace_of(w(1)).expect("window 1's");
    for _ in 0..witty_core::MAX_GIT_TABS {
        let _ =
            h.r.model
                .open_git(ws, witty_core::GitTab::new(None, None), true);
    }
    let _ = h.sent(1);
    h.from(
        1,
        ClientMsg::OpenGit {
            workspace: ws.into(),
            target: witty_protocol::GitOpen::Picker,
            another: true,
        },
        h.r.now,
    );
    let name = &h.r.model.workspace(ws).unwrap().name;
    let notice = ServerMsg::notice(format!(
        "Workspace “{name}” already has 128 Git tabs. Close one to open another."
    ));
    let sent = h.sent(1);
    assert!(sent.contains(&notice), "{sent:?}");
    assert_eq!(h.r.model.room(ws), MAX_WORKSPACE_TERMINALS - 1);
}
