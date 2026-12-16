//! The tests of [`Model::adopt_repo`]: a workspace follows its lone terminal from repo to repo.

use super::*;
use crate::context::TerminalContext;
use crate::layout::SplitDir;
use crate::lifecycle::test_support::{ctx, first_terminal, two_windows, w};
use crate::lifecycle::{Effect, Model};

fn rid(repo: &str) -> RepoId {
    RepoId::new(format!("{repo}/.git"))
}

const NONE: [Effect; 0] = [];

/// Splits workspace `a`'s first terminal; returns (original, new).
fn split_a(m: &mut Model, a: WorkspaceId) -> (TerminalId, TerminalId) {
    let t0 = first_terminal(m, a);
    let fx = m.split(a, t0, SplitDir::Right, None);
    (t0, crate::lifecycle::test_support::spawned(&fx)[0])
}

#[test]
fn adopt_repo_names_a_fresh_workspace_after_its_repo() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/jetty"));
    let fx = m.adopt_repo(b);
    assert_eq!(fx, vec![Effect::WorkspaceChanged(b)]);
    let wk = m.workspace(b).unwrap();
    assert_eq!(wk.name, "jetty");
    assert_eq!(wk.repo, Some(rid("/r/jetty")));
    assert!(!wk.renamed);
}

#[test]
fn adopt_repo_needs_one_terminal_and_a_free_repo() {
    let (mut m, a, b) = two_windows();
    // Two terminals in `a`: no change.
    let (t0, t1) = split_a(&mut m, a);
    m.set_context(t0, ctx("/r/jetty"));
    m.set_context(t1, ctx("/r/jetty"));
    let before = m.workspace(a).unwrap().clone();
    assert_eq!(m.adopt_repo(a), NONE);
    assert_eq!(m.workspace(a), Some(&before));
    // `b` adopts; a second workspace with the same repo may not.
    let tb = first_terminal(&m, b);
    m.set_context(tb, ctx("/r/jetty"));
    let (c, _) = m.attach_window(w(3)).unwrap();
    let tc = first_terminal(&m, c);
    m.set_context(tc, ctx("/r/jetty"));
    assert_ne!(m.adopt_repo(b), NONE);
    let before = m.workspace(c).unwrap().clone();
    assert_eq!(m.adopt_repo(c), NONE);
    assert_eq!(m.workspace(c), Some(&before));
    // A second call on `b`: no change.
    assert_eq!(m.adopt_repo(b), NONE);
    // No context at all, or an unknown workspace: no change.
    assert_eq!(m.adopt_repo(WorkspaceId::from(999)), NONE);
}

#[test]
fn adopt_repo_keeps_a_renamed_name() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/jetty"));
    m.rename_workspace(b, "mine".into());
    assert_ne!(m.adopt_repo(b), NONE);
    let wk = m.workspace(b).unwrap();
    assert_eq!(wk.name, "mine");
    assert_eq!(wk.repo, Some(rid("/r/jetty")));
}

#[test]
fn adopt_repo_follows_a_lone_terminal_into_another_repo() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/jetty"));
    m.adopt_repo(b);
    m.set_context(t, ctx("/r/other"));
    assert_eq!(m.adopt_repo(b), vec![Effect::WorkspaceChanged(b)]);
    let wk = m.workspace(b).unwrap();
    assert_eq!(wk.name, "other");
    assert_eq!(wk.repo, Some(rid("/r/other")));
    assert!(!wk.renamed);
    // Back again: it follows back, and takes its old name.
    m.set_context(t, ctx("/r/jetty"));
    assert_ne!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().name, "jetty");
}

#[test]
fn adopt_repo_keeps_the_repo_when_the_lone_terminal_leaves_every_repo() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/jetty"));
    m.adopt_repo(b);
    m.set_context(t, TerminalContext { git: None });
    let before = m.workspace(b).unwrap().clone();
    assert_eq!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b), Some(&before));
}

#[test]
fn adopt_repo_does_not_follow_into_a_repo_with_a_workspace() {
    let (mut m, _a, b) = two_windows();
    let (c, _) = m.attach_window(w(3)).unwrap();
    let tc = first_terminal(&m, c);
    m.set_context(tc, ctx("/r/other"));
    assert_ne!(m.adopt_repo(c), NONE);
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/jetty"));
    m.adopt_repo(b);
    m.set_context(t, ctx("/r/other"));
    let before = m.workspace(b).unwrap().clone();
    assert_eq!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b), Some(&before));
}

#[test]
fn adopt_repo_follows_but_keeps_a_renamed_name() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/jetty"));
    m.adopt_repo(b);
    m.rename_workspace(b, "mine".into());
    m.set_context(t, ctx("/r/other"));
    assert_ne!(m.adopt_repo(b), NONE);
    let wk = m.workspace(b).unwrap();
    assert_eq!(wk.name, "mine");
    assert_eq!(wk.repo, Some(rid("/r/other")));
}

#[test]
fn adopt_repo_avoids_taken_names() {
    let (mut m, a, b) = two_windows();
    m.rename_workspace(a, "jetty".into());
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/jetty"));
    m.adopt_repo(b);
    assert_eq!(m.workspace(b).unwrap().name, "jetty-2");
}

/// Starts `ws`'s scratch terminal; returns it.
fn start_scratch(m: &mut Model, ws: WorkspaceId) -> TerminalId {
    m.toggle_scratch(ws, None);
    m.workspace(ws).unwrap().scratch.unwrap().terminal
}

#[test]
fn a_scratch_terminal_does_not_stop_adoption() {
    let (mut m, _a, b) = two_windows();
    start_scratch(&mut m, b);
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/jetty"));
    assert_eq!(m.adopt_repo(b), vec![Effect::WorkspaceChanged(b)]);
    assert_eq!(m.workspace(b).unwrap().repo, Some(rid("/r/jetty")));
    assert_eq!(m.workspace(b).unwrap().name, "jetty");
}

#[test]
fn the_scratch_terminals_own_repo_changes_nothing() {
    let (mut m, _a, b) = two_windows();
    let s = start_scratch(&mut m, b);
    let t = first_terminal(&m, b);
    m.set_context(s, ctx("/r/scratch"));
    m.set_context(t, ctx("/r/jetty"));
    assert_ne!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().repo, Some(rid("/r/jetty")));
    // The scratch terminal moving to another repo does not move the workspace.
    m.set_context(s, ctx("/r/elsewhere"));
    assert_eq!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().repo, Some(rid("/r/jetty")));
}

#[test]
fn a_scratch_terminal_does_not_make_two_tabs_or_a_split_adopt() {
    let (mut m, a, b) = two_windows();
    // A split, with a scratch terminal besides.
    start_scratch(&mut m, a);
    let (t0, t1) = split_a(&mut m, a);
    m.set_context(t0, ctx("/r/jetty"));
    m.set_context(t1, ctx("/r/jetty"));
    assert_eq!(m.adopt_repo(a), NONE);
    // Two tabs.
    start_scratch(&mut m, b);
    m.new_tab(b, None);
    let tb = first_terminal(&m, b);
    m.set_context(tb, ctx("/r/other"));
    assert_eq!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().repo, None);
}

#[test]
fn a_lone_terminal_is_adopted_or_offered_never_neither() {
    for scratch in [false, true] {
        for taken in [false, true] {
            let (mut m, _a, b) = two_windows();
            if scratch {
                start_scratch(&mut m, b);
            }
            if taken {
                let (c, _) = m.attach_window(w(3)).unwrap();
                let tc = first_terminal(&m, c);
                m.set_context(tc, ctx("/r/jetty"));
                assert_ne!(m.adopt_repo(c), NONE);
            }
            let t = first_terminal(&m, b);
            m.set_context(t, ctx("/r/start"));
            let change = m.set_context(t, ctx("/r/jetty")).unwrap();
            let label = format!("scratch {scratch}, repo taken {taken}");
            // Alone, the terminal is never offered a move it cannot make.
            assert_eq!(change.offer, None, "{label}");
            let fx = m.adopt_repo(b);
            if taken {
                assert_eq!(fx, NONE, "{label}");
                assert_eq!(m.workspace(b).unwrap().repo, None, "{label}");
            } else {
                assert_eq!(fx, vec![Effect::WorkspaceChanged(b)], "{label}");
                assert_eq!(
                    m.workspace(b).unwrap().repo,
                    Some(rid("/r/jetty")),
                    "{label}"
                );
            }
            // With a neighbour, the same change is offered, and nothing adopts.
            let (mut m, a, _b) = two_windows();
            if scratch {
                start_scratch(&mut m, a);
            }
            let (t0, _t1) = split_a(&mut m, a);
            m.set_context(t0, ctx("/r/start"));
            let change = m.set_context(t0, ctx("/r/jetty")).unwrap();
            assert_eq!(change.offer, ctx("/r/jetty").git, "{label}");
            assert_eq!(m.adopt_repo(a), NONE, "{label}");
        }
    }
}

#[test]
fn following_into_a_clone_of_the_same_name_keeps_the_name() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/jetty"));
    m.adopt_repo(b);
    assert_eq!(m.workspace(b).unwrap().name, "jetty");
    // A clone with the same name: the workspace's own name is free to itself.
    m.set_context(t, ctx("/q/jetty"));
    assert_eq!(m.adopt_repo(b), vec![Effect::WorkspaceChanged(b)]);
    let wk = m.workspace(b).unwrap();
    assert_eq!(wk.name, "jetty");
    assert_eq!(wk.repo, Some(rid("/q/jetty")));
}

#[test]
fn following_into_a_clone_keeps_a_numbered_name_while_another_has_the_plain_one() {
    let (mut m, _a, b) = two_windows();
    let (a, _) = m.attach_window(w(3)).unwrap();
    let ta = first_terminal(&m, a);
    m.set_context(ta, ctx("/r/jetty"));
    assert_ne!(m.adopt_repo(a), NONE);
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/s/jetty"));
    m.adopt_repo(b);
    assert_eq!(m.workspace(b).unwrap().name, "jetty-2");
    m.set_context(t, ctx("/q/jetty"));
    assert_ne!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().name, "jetty-2");
    assert_eq!(m.workspace(a).unwrap().name, "jetty");
}

#[test]
fn following_into_a_clone_leaves_a_renamed_workspace_alone() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/jetty"));
    m.adopt_repo(b);
    m.rename_workspace(b, "mine".into());
    m.set_context(t, ctx("/q/jetty"));
    assert_ne!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().name, "mine");
}
