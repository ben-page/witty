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
