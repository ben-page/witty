//! The Overview's repo line and its grouping: what a workspace's header says about the repositories, worktrees and
//! branches of its terminals. The fixtures are the parent's.

use super::*;

/// The contexts of `terms`, the ones without context left out.
fn contexts(terms: &[OverviewTerminal]) -> Vec<&ContextView> {
    terms
        .iter()
        .filter_map(|t| t.view.context.as_ref())
        .collect()
}

#[test]
fn repo_line_without_context_is_empty() {
    let terms = [idle(1), idle(2)];
    assert_eq!(model::repo_line("notes", &contexts(&terms)), "");
}

#[test]
fn repo_line_one_worktree_shows_repo_and_the_most_reported_branch() {
    let wt = Some("/src/jetty");
    let terms = [
        in_repo(idle(1), wt, "fix"),
        in_repo(idle(2), wt, "main"),
        idle(3),
        in_repo(idle(4), wt, "main"),
    ];
    assert_eq!(
        model::repo_line("notes", &contexts(&terms)),
        "jetty \u{b7} main"
    );
    // A tie goes to the branch reported first.
    let terms = [in_repo(idle(1), wt, "fix"), in_repo(idle(2), wt, "main")];
    assert_eq!(
        model::repo_line("notes", &contexts(&terms)),
        "jetty \u{b7} fix"
    );
}

#[test]
fn repo_line_one_worktree_of_the_workspaces_own_repo_shows_only_the_branch() {
    let terms = [in_repo(idle(1), Some("/src/jetty"), "main")];
    assert_eq!(model::repo_line("jetty", &contexts(&terms)), "\u{b7} main");
}

#[test]
fn repo_line_several_worktrees_shows_the_repo_unless_it_is_the_workspace() {
    let terms = [
        in_repo(idle(1), Some("/src/jetty"), "main"),
        in_repo(idle(2), Some("/src/jetty-feat"), "feat"),
    ];
    assert_eq!(model::repo_line("notes", &contexts(&terms)), "jetty");
    assert_eq!(model::repo_line("jetty", &contexts(&terms)), "");
}

#[test]
fn repo_line_several_repos_lists_them_in_order_of_first_appearance() {
    let terms = [
        in_named_repo(idle(1), "notes", Some("/src/notes"), "main"),
        in_repo(idle(2), Some("/src/jetty"), "main"),
        in_named_repo(idle(3), "notes", Some("/src/notes"), "main"),
    ];
    assert_eq!(model::repo_line("x", &contexts(&terms)), "notes, jetty");
}

#[test]
fn repo_line_unknown_branch_leaves_the_branch_out() {
    let mut t = in_repo(idle(1), Some("/src/jetty"), "x");
    if let Some(c) = t.view.context.as_mut() {
        c.branch = BranchView::Unknown;
    }
    let terms = [t];
    assert_eq!(model::repo_line("notes", &contexts(&terms)), "jetty");
    assert_eq!(model::repo_line("jetty", &contexts(&terms)), "");
}

#[test]
fn single_worktree_workspace_has_no_group_row() {
    let wt = Some("/src/jetty");
    let w = ws(
        1,
        "notes",
        Some(1),
        None,
        vec![
            tab(10, "a", vec![in_repo(idle(1), wt, "main")]),
            tab(11, "b", vec![idle(2)]),
            tab(12, "c", vec![in_repo(idle(3), wt, "main")]),
        ],
    );
    let r = all_rows(&view(vec![w]), &[], Some(1));
    assert!(
        matches!(&r[0], Row::Workspace { repo_line, .. } if repo_line == "jetty \u{b7} main"),
        "{r:?}"
    );
    // Its terminals follow the header directly, in tab order, at depth 1.
    assert_eq!(ids(&r), [1, 2, 3]);
    assert_eq!(r.len(), 4, "{r:?}");
    assert!(
        r[1..]
            .iter()
            .all(|row| matches!(row, Row::Terminal { grouped: false, .. })),
        "{r:?}"
    );
    let t = row_text::texts(&r, GroupBy::Workspace, None);
    assert!(t[1..].iter().all(|t| t.depth == 1));
}
