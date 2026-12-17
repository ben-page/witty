//! Auto workspace per repo end to end, with a fake context service mapping
//! two folders to repos `a` and `b`: a window's workspace adopts the repo
//! its only terminal starts in or enters, a terminal that enters another
//! repo offers a move unless it is its workspace's only terminal, and "Move
//! to *repo* workspace" follows in switcher mode. With the setting off none
//! of it happens. On scripted terminals. Where a new or reopened tab goes is
//! `auto_workspace_new_tab.rs`.

#![allow(clippy::expect_used)]
mod common;

use common::auto_workspace::{
    adopted_window, connect_in, git, launch_tab_in, repo_id, repo_of, rig, rig_with, set_prefs,
    settle, spec_in, split_in, wait_entry,
};
use common::{leaves, osc7_report, script};
use witty_core::{Branch, GitContext, RepoId, TerminalContext};
use witty_protocol::{
    BranchView, ClientMsg, LaunchPlace, MAX_TITLE, ServerMsg, SplitDir, TerminalId, WindowModeView,
    WorkspaceView, validate_server_msg,
};

fn branch_of(ws: &WorkspaceView, t: u64) -> Option<BranchView> {
    ws.terminals
        .iter()
        .find(|v| v.id.0 == t)
        .and_then(|v| v.context.as_ref())
        .map(|c| c.branch.clone())
}

/// A git context for the repository rooted at `root` whose name and branch
/// are 300 characters: more than the wire carries.
fn long_named(root: &str) -> TerminalContext {
    let long = "\u{e9}".repeat(300);
    TerminalContext {
        git: Some(GitContext {
            repo: RepoId::new(repo_id(root)),
            repo_name: long.clone(),
            worktree: Some(root.to_owned()),
            branch: Branch::Named(long),
        }),
    }
}

#[test]
fn first_window_adopts_its_repo() {
    // The prefs are handled before the first context: adoption comes with
    // that context.
    let rig = rig_with(true, true);
    let (mut c, t) = connect_in(&rig.server, &rig.a);
    set_prefs(&c, WindowModeView::Window, true);
    settle(&mut c);
    let before = c.workspace.clone().expect("view");
    assert_eq!(before.repo, None);
    assert_eq!(repo_of(&before, t), None, "no context yet");

    rig.gate.release();
    let a_repo = repo_id(&rig.a);
    let view = c.wait_workspace(|w| w.repo.as_deref() == Some(a_repo.as_str()));
    assert_eq!(view.id, before.id);
    assert_eq!(view.name, "a");
    // The list clients show carries the adoption too.
    wait_entry(&mut c, view.id, |s| {
        s.name == "a" && s.repo.as_deref() == Some(a_repo.as_str())
    });
}

/// The prefs are handled after the first context: adoption comes with them.
#[test]
fn first_window_adopts_its_repo_when_prefs_arrive_late() {
    let rig = rig(true);
    let (mut c, t) = connect_in(&rig.server, &rig.a);
    let a_repo = repo_id(&rig.a);
    let before = c.wait_workspace(|w| repo_of(w, t).as_deref() == Some(a_repo.as_str()));
    assert_eq!(before.repo, None, "no adoption while auto is off");

    set_prefs(&c, WindowModeView::Window, true);
    let view = c.wait_workspace(|w| w.repo.as_deref() == Some(a_repo.as_str()));
    assert_eq!(view.name, "a");
    assert_eq!(view.id, before.id);
    wait_entry(&mut c, view.id, |s| {
        s.name == "a" && s.repo.as_deref() == Some(a_repo.as_str())
    });
}

#[test]
fn cd_from_outside_any_repo_adopts_the_repo() {
    // The first context is outside any repo, so nothing is adopted; a `cd`
    // into `a`, which has no workspace, is: the repo changed and the
    // terminal is the workspace's only one. It is not offered a move.
    let rig = rig(true);
    let (mut c, t) = connect_in(&rig.server, &rig.c);
    set_prefs(&c, WindowModeView::Window, true);
    settle(&mut c);
    let before = c.workspace.clone().expect("view");
    assert_eq!(before.repo, None);

    script(&rig.spawner, t).output(&osc7_report(&rig.a));
    let a_repo = repo_id(&rig.a);
    let view = c.wait_workspace(|w| w.repo.as_deref() == Some(a_repo.as_str()));
    assert_eq!(view.id, before.id);
    assert_eq!(view.name, "a");
    assert_eq!(repo_of(&view, t), Some(a_repo.clone()));
    wait_entry(&mut c, view.id, |s| {
        s.name == "a" && s.repo.as_deref() == Some(a_repo.as_str())
    });
    settle(&mut c);
    assert!(c.repo_offers.is_empty(), "{:?}", c.repo_offers);
}

#[test]
fn a_window_with_a_scratch_terminal_adopts_its_repo() {
    // The scratch terminal belongs to the workspace and is not a second
    // terminal: with one running, a `cd` into `a` still adopts the repo.
    let rig = rig(true);
    let (mut c, t) = connect_in(&rig.server, &rig.c);
    set_prefs(&c, WindowModeView::Window, true);
    c.send(&ClientMsg::ToggleScratch);
    let before = c.wait_workspace(|w| w.scratch.is_some());
    assert_eq!(before.repo, None);
    settle(&mut c);

    script(&rig.spawner, t).output(&osc7_report(&rig.a));
    let a_repo = repo_id(&rig.a);
    let view = c.wait_workspace(|w| w.repo.as_deref() == Some(a_repo.as_str()));
    assert_eq!(view.id, before.id);
    assert_eq!(view.name, "a");
    assert!(
        view.scratch.is_some(),
        "the scratch terminal is still there"
    );
    settle(&mut c);
    assert!(c.repo_offers.is_empty(), "{:?}", c.repo_offers);
}

#[test]
fn lone_terminal_entering_a_repo_with_a_workspace_gets_nothing() {
    // `b` has a workspace in another window. A lone terminal that enters
    // `b` cannot move there (it is its workspace's only terminal), and its
    // workspace cannot adopt `b`: no offer, no adoption.
    let rig = rig(true);
    let (mut d, _u) = connect_in(&rig.server, &rig.b);
    set_prefs(&d, WindowModeView::Window, true);
    let b_repo = repo_id(&rig.b);
    d.wait_workspace(|w| w.repo.as_deref() == Some(b_repo.as_str()));

    let (mut c, t) = connect_in(&rig.server, &rig.c);
    set_prefs(&c, WindowModeView::Window, true);
    settle(&mut c);
    let before = c.workspace.clone().expect("view");
    script(&rig.spawner, t).output(&osc7_report(&rig.b));
    c.wait_workspace(|w| repo_of(w, t).as_deref() == Some(b_repo.as_str()));
    settle(&mut c);
    assert!(c.repo_offers.is_empty(), "{:?}", c.repo_offers);
    let view = c.workspace.clone().expect("view");
    assert_eq!(view.repo, None, "adopted a repo with a workspace");
    assert_eq!(view.name, before.name);
}

#[test]
fn lone_terminal_entering_another_repo_takes_its_workspace_along() {
    // A workspace adopted `a`; its only terminal enters `b`, which has no
    // workspace: the workspace follows it to `b` (#370), with no offer.
    // Leaving every repo then keeps `b`.
    let rig = rig(true);
    let (mut c, t, before) = adopted_window(&rig, WindowModeView::Window);
    assert_eq!(before.name, "a");

    script(&rig.spawner, t).output(&osc7_report(&rig.b));
    let b_repo = repo_id(&rig.b);
    let view = c.wait_workspace(|w| w.repo.as_deref() == Some(b_repo.as_str()));
    assert_eq!(view.id, before.id);
    assert_eq!(view.name, "b");
    wait_entry(&mut c, view.id, |s| {
        s.name == "b" && s.repo.as_deref() == Some(b_repo.as_str())
    });

    script(&rig.spawner, t).output(&osc7_report(&rig.c));
    c.wait_workspace(|w| repo_of(w, t).is_none());
    settle(&mut c);
    let view = c.workspace.clone().expect("view");
    assert_eq!(view.repo.as_deref(), Some(b_repo.as_str()));
    assert_eq!(view.name, "b");
    assert!(c.repo_offers.is_empty(), "{:?}", c.repo_offers);
}

#[test]
fn long_git_names_reach_the_window_within_the_caps() {
    let rig = rig(true);
    rig.map.insert(&rig.c, long_named(&rig.c));
    let (mut c, t) = connect_in(&rig.server, &rig.c);
    set_prefs(&c, WindowModeView::Window, true);
    let c_repo = repo_id(&rig.c);
    let view = c.wait_workspace(|w| w.repo.as_deref() == Some(c_repo.as_str()));
    assert_eq!(repo_of(&view, t), Some(c_repo.clone()));
    assert_eq!(
        validate_server_msg(&ServerMsg::Workspace(view.clone())),
        Ok(())
    );
    wait_entry(&mut c, view.id, |s| {
        s.repo.as_deref() == Some(c_repo.as_str())
    });
    let list = c.workspaces.clone().expect("list");
    assert_eq!(
        validate_server_msg(&ServerMsg::Workspaces(witty_protocol::WireVec::cut(list))),
        Ok(())
    );

    // An offer for that repo carries the name cut too.
    let (mut d, u, _) = adopted_window(&rig, WindowModeView::Window);
    let pane = split_in(&mut d, u, &rig.a);
    script(&rig.spawner, pane).output(&osc7_report(&rig.c));
    d.wait_until("an offer", |d| !d.repo_offers.is_empty());
    let (term, repo, repo_name) = d.repo_offers[0].clone();
    assert_eq!((term, repo.as_str()), (pane, c_repo.as_str()));
    assert_eq!(repo_name, "\u{e9}".repeat(MAX_TITLE));
}

#[test]
fn cd_into_another_repo_sends_one_offer() {
    let rig = rig(true);
    let (mut c, t, _view) = adopted_window(&rig, WindowModeView::Window);
    let (a_repo, b_repo) = (repo_id(&rig.a), repo_id(&rig.b));
    // A second terminal, so `t` is not alone in its workspace and can move.
    split_in(&mut c, t, &rig.a);

    script(&rig.spawner, t).output(&osc7_report(&rig.b));
    c.wait_until("an offer", |c| !c.repo_offers.is_empty());
    assert_eq!(c.repo_offers, vec![(t, b_repo.clone(), "b".to_owned())]);

    // A branch change in the same repo offers nothing.
    rig.map.insert(&rig.b, git(&rig.b, "b", "topic"));
    script(&rig.spawner, t).output(b"\x1b]133;A\x07");
    c.wait_workspace(|w| {
        branch_of(w, t) == Some(BranchView::Named(witty_protocol::WireName::cut("topic")))
    });

    // Back into the workspace's own repo: nothing to offer.
    script(&rig.spawner, t).output(&osc7_report(&rig.a));
    c.wait_workspace(|w| repo_of(w, t).as_deref() == Some(a_repo.as_str()));

    // Into `b` again: the repo changed again.
    script(&rig.spawner, t).output(&osc7_report(&rig.b));
    c.wait_until("a second offer", |c| c.repo_offers.len() >= 2);
    settle(&mut c);
    assert_eq!(
        c.repo_offers,
        vec![
            (t, b_repo.clone(), "b".to_owned()),
            (t, b_repo, "b".to_owned())
        ],
        "exactly one offer per move into another repo"
    );
}

#[test]
fn move_to_repo_workspace_follows_in_switcher_mode() {
    let rig = rig(true);
    let (mut c, t, a_view) = adopted_window(&rig, WindowModeView::Switcher);
    c.send(&ClientMsg::Launch {
        spec: spec_in(&rig.b),
        place: LaunchPlace::Split {
            term: TerminalId::from(t),
            dir: SplitDir::Right,
        },
    });
    let b_repo = repo_id(&rig.b);
    let split = c.wait_workspace(|w| {
        leaves(&w.tabs[0])
            .iter()
            .any(|p| *p != t && repo_of(w, *p).as_deref() == Some(b_repo.as_str()))
    });
    let pane = leaves(&split.tabs[0])
        .into_iter()
        .find(|p| *p != t)
        .expect("the new pane");

    c.send(&ClientMsg::MoveTerminalToWorkspace {
        term: TerminalId::from(pane),
        to: witty_protocol::WorkspaceTarget::Repo,
    });
    let b = c.wait_workspace(|w| w.name == "b");
    assert_eq!(b.tabs.len(), 1);
    assert_eq!(leaves(&b.tabs[0]), vec![pane]);
    wait_entry(&mut c, a_view.id, |s| !s.shown && s.tabs == 1);
    assert!(c.opened.is_empty(), "no OpenWindow: {:?}", c.opened);
}

#[test]
fn auto_off_never_places_or_offers() {
    let rig = rig(true);
    let (mut c, t) = connect_in(&rig.server, &rig.a);
    let (a_repo, b_repo) = (repo_id(&rig.a), repo_id(&rig.b));
    let first = c.wait_workspace(|w| repo_of(w, t).as_deref() == Some(a_repo.as_str()));

    launch_tab_in(&c, &rig.b);
    let after = c.wait_workspace(|w| w.tabs.len() == 2);
    assert_eq!(after.id, first.id);

    script(&rig.spawner, t).output(&osc7_report(&rig.b));
    c.wait_workspace(|w| repo_of(w, t).as_deref() == Some(b_repo.as_str()));
    settle(&mut c);
    assert!(c.repo_offers.is_empty(), "{:?}", c.repo_offers);
    let view = c.workspace.clone().expect("view");
    assert_eq!(view.repo, None, "no adoption");
    assert_ne!(view.name, "a");
    assert_eq!(c.workspaces.as_ref().map(Vec::len), Some(1));
    assert!(c.opened.is_empty() && c.notices.is_empty());
}
