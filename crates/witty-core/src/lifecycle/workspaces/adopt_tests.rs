//! The tests of [`Model::adopt_repo`]: a workspace follows its lone terminal from repo to repo.

use super::*;
use crate::context::TerminalContext;
use crate::lifecycle::test_support::{ctx, first_terminal, split_a, two_windows, w};
use crate::lifecycle::{Effect, Model};

fn rid(repo: &str) -> RepoId {
    RepoId::new(format!("{repo}/.git"))
}

const NONE: [Effect; 0] = [];

#[test]
fn adopt_repo_names_a_fresh_workspace_after_its_repo() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/witty"));
    let fx = m.adopt_repo(b);
    assert_eq!(fx, vec![Effect::WorkspaceChanged(b)]);
    let wk = m.workspace(b).unwrap();
    assert_eq!(wk.name, "witty");
    assert_eq!(wk.repo, Some(rid("/r/witty")));
    assert!(!wk.renamed);
}

#[test]
fn adopt_repo_needs_one_terminal_and_a_free_repo() {
    let (mut m, a, b) = two_windows();
    // Two terminals in `a`: no change.
    let (t0, t1) = split_a(&mut m, a);
    m.set_context(t0, ctx("/r/witty"));
    m.set_context(t1, ctx("/r/witty"));
    let before = m.workspace(a).unwrap().clone();
    assert_eq!(m.adopt_repo(a), NONE);
    assert_eq!(m.workspace(a), Some(&before));
    // `b` adopts; a second workspace with the same repo may not.
    let tb = first_terminal(&m, b);
    m.set_context(tb, ctx("/r/witty"));
    let (c, _) = m.attach_window(w(3)).unwrap();
    let tc = first_terminal(&m, c);
    m.set_context(tc, ctx("/r/witty"));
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
    m.set_context(t, ctx("/r/witty"));
    m.rename_workspace(b, "mine".into());
    assert_ne!(m.adopt_repo(b), NONE);
    let wk = m.workspace(b).unwrap();
    assert_eq!(wk.name, "mine");
    assert_eq!(wk.repo, Some(rid("/r/witty")));
}

#[test]
fn adopt_repo_follows_a_lone_terminal_into_another_repo() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/witty"));
    m.adopt_repo(b);
    m.set_context(t, ctx("/r/other"));
    assert_eq!(m.adopt_repo(b), vec![Effect::WorkspaceChanged(b)]);
    let wk = m.workspace(b).unwrap();
    assert_eq!(wk.name, "other");
    assert_eq!(wk.repo, Some(rid("/r/other")));
    assert!(!wk.renamed);
    // Back again: it follows back, and takes its old name.
    m.set_context(t, ctx("/r/witty"));
    assert_ne!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().name, "witty");
}

#[test]
fn adopt_repo_keeps_the_repo_when_the_lone_terminal_leaves_every_repo() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/witty"));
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
    m.set_context(t, ctx("/r/witty"));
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
    m.set_context(t, ctx("/r/witty"));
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
    m.rename_workspace(a, "witty".into());
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/witty"));
    m.adopt_repo(b);
    assert_eq!(m.workspace(b).unwrap().name, "witty-2");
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
    m.set_context(t, ctx("/r/witty"));
    assert_eq!(m.adopt_repo(b), vec![Effect::WorkspaceChanged(b)]);
    assert_eq!(m.workspace(b).unwrap().repo, Some(rid("/r/witty")));
    assert_eq!(m.workspace(b).unwrap().name, "witty");
}

#[test]
fn the_scratch_terminals_own_repo_changes_nothing() {
    let (mut m, _a, b) = two_windows();
    let s = start_scratch(&mut m, b);
    let t = first_terminal(&m, b);
    m.set_context(s, ctx("/r/scratch"));
    m.set_context(t, ctx("/r/witty"));
    assert_ne!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().repo, Some(rid("/r/witty")));
    // The scratch terminal moving to another repo does not move the workspace.
    m.set_context(s, ctx("/r/elsewhere"));
    assert_eq!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().repo, Some(rid("/r/witty")));
}

#[test]
fn a_scratch_terminal_does_not_make_two_tabs_or_a_split_adopt() {
    let (mut m, a, b) = two_windows();
    // A split, with a scratch terminal besides.
    start_scratch(&mut m, a);
    let (t0, t1) = split_a(&mut m, a);
    m.set_context(t0, ctx("/r/witty"));
    m.set_context(t1, ctx("/r/witty"));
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
                m.set_context(tc, ctx("/r/witty"));
                assert_ne!(m.adopt_repo(c), NONE);
            }
            let t = first_terminal(&m, b);
            m.set_context(t, ctx("/r/start"));
            let change = m.set_context(t, ctx("/r/witty")).unwrap();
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
                    Some(rid("/r/witty")),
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
            let change = m.set_context(t0, ctx("/r/witty")).unwrap();
            assert_eq!(change.offer, ctx("/r/witty").git, "{label}");
            assert_eq!(m.adopt_repo(a), NONE, "{label}");
        }
    }
}

#[test]
fn following_into_a_clone_of_the_same_name_keeps_the_name() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/witty"));
    m.adopt_repo(b);
    assert_eq!(m.workspace(b).unwrap().name, "witty");
    // A clone with the same name: the workspace's own name is free to itself.
    m.set_context(t, ctx("/q/witty"));
    assert_eq!(m.adopt_repo(b), vec![Effect::WorkspaceChanged(b)]);
    let wk = m.workspace(b).unwrap();
    assert_eq!(wk.name, "witty");
    assert_eq!(wk.repo, Some(rid("/q/witty")));
}

#[test]
fn following_into_a_clone_keeps_a_numbered_name_while_another_has_the_plain_one() {
    let (mut m, _a, b) = two_windows();
    let (a, _) = m.attach_window(w(3)).unwrap();
    let ta = first_terminal(&m, a);
    m.set_context(ta, ctx("/r/witty"));
    assert_ne!(m.adopt_repo(a), NONE);
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/s/witty"));
    m.adopt_repo(b);
    assert_eq!(m.workspace(b).unwrap().name, "witty-2");
    m.set_context(t, ctx("/q/witty"));
    assert_ne!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().name, "witty-2");
    assert_eq!(m.workspace(a).unwrap().name, "witty");
}

#[test]
fn following_into_a_clone_leaves_a_renamed_workspace_alone() {
    let (mut m, _a, b) = two_windows();
    let t = first_terminal(&m, b);
    m.set_context(t, ctx("/r/witty"));
    m.adopt_repo(b);
    m.rename_workspace(b, "mine".into());
    m.set_context(t, ctx("/q/witty"));
    assert_ne!(m.adopt_repo(b), NONE);
    assert_eq!(m.workspace(b).unwrap().name, "mine");
}
