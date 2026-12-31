//! The Overview's repo line and its grouping: what a workspace's header says about the repositories, worktrees and
//! branches of its terminals. The fixtures are the parent's.

use super::*;

/// The repo line of a workspace `ws_name` whose tabs hold `terms`, alone in the Overview.
fn repo_line(ws_name: &str, terms: &[OverviewTerminal]) -> String {
    let contexts: Vec<&ContextView> = terms
        .iter()
        .filter_map(|t| t.view.context.as_ref())
        .collect();
    let labels = crate::context::RepoLabels::of(contexts.iter().copied());
    model::repo_line(ws_name, &contexts, &labels)
}

/// `t` in the main worktree of the clone at `folder`, on `main`.
fn in_clone(t: OverviewTerminal, folder: &str) -> OverviewTerminal {
    let name = folder.rsplit('/').next().unwrap_or(folder);
    in_repo_at(t, &format!("{folder}/.git"), name, Some(folder), "main")
}

/// A workspace `name` in window `id`, with one tab holding `terms`.
pub(super) fn one_tab(id: u64, name: &str, terms: Vec<OverviewTerminal>) -> OverviewWorkspace {
    ws(id, name, Some(id), None, vec![tab(id * 10, "a", terms)])
}

/// The repo lines of the workspace rows in `r`.
pub(super) fn repo_lines(r: &[Row]) -> Vec<&str> {
    r.iter()
        .filter_map(|row| match row {
            Row::Workspace { repo_line, .. } => Some(repo_line.as_str()),
            _ => None,
        })
        .collect()
}

/// The worktree headings in `r`.
pub(super) fn headings(r: &[Row]) -> Vec<&str> {
    r.iter()
        .filter_map(|row| match row {
            Row::Group { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect()
}

/// The workspace grouping of `v` cut by `opts`, in window 1.
pub(super) fn listed(v: &OverviewView, opts: &ListOptions) -> Vec<Row> {
    rows(
        v,
        &[],
        opts,
        &Collapsed::default(),
        Some(WindowId::from(1)),
        None,
    )
}

/// The workspace grouping searched for `query`.
pub(super) fn searched(query: &str) -> ListOptions {
    ListOptions {
        query: query.to_owned(),
        ..workspace_list(StateFilter::All)
    }
}

#[test]
fn repo_line_without_context_is_empty() {
    let terms = [idle(1), idle(2)];
    assert_eq!(repo_line("notes", &terms), "");
}

#[test]
fn repo_line_one_worktree_shows_repo_and_the_most_reported_branch() {
    let wt = Some("/src/witty");
    let terms = [
        in_repo(idle(1), wt, "fix"),
        in_repo(idle(2), wt, "main"),
        idle(3),
        in_repo(idle(4), wt, "main"),
    ];
    assert_eq!(repo_line("notes", &terms), "witty \u{b7} main");
    // A tie goes to the branch reported first.
    let terms = [in_repo(idle(1), wt, "fix"), in_repo(idle(2), wt, "main")];
    assert_eq!(repo_line("notes", &terms), "witty \u{b7} fix");
}

#[test]
fn repo_line_one_worktree_of_the_workspaces_own_repo_shows_only_the_branch() {
    let terms = [in_repo(idle(1), Some("/src/witty"), "main")];
    assert_eq!(repo_line("witty", &terms), "\u{b7} main");
}

#[test]
fn repo_line_several_worktrees_shows_the_repo_unless_it_is_the_workspace() {
    let terms = [
        in_repo(idle(1), Some("/src/witty"), "main"),
        in_repo(idle(2), Some("/src/witty-feat"), "feat"),
    ];
    assert_eq!(repo_line("notes", &terms), "witty");
    assert_eq!(repo_line("witty", &terms), "");
}

#[test]
fn repo_line_several_repos_lists_them_in_order_of_first_appearance() {
    let terms = [
        in_named_repo(idle(1), "notes", Some("/src/notes"), "main"),
        in_repo(idle(2), Some("/src/witty"), "main"),
        in_named_repo(idle(3), "notes", Some("/src/notes"), "main"),
    ];
    assert_eq!(repo_line("x", &terms), "notes, witty");
}

#[test]
fn repo_line_unknown_branch_leaves_the_branch_out() {
    let mut t = in_repo(idle(1), Some("/src/witty"), "x");
    if let Some(c) = t.view.context.as_mut() {
        c.branch = BranchView::Unknown;
    }
    let terms = [t];
    assert_eq!(repo_line("notes", &terms), "witty");
    assert_eq!(repo_line("witty", &terms), "");
}

#[test]
fn single_worktree_workspace_has_no_group_row() {
    let wt = Some("/src/witty");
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
        matches!(&r[0], Row::Workspace { repo_line, .. } if repo_line == "witty \u{b7} main"),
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

#[test]
fn two_clones_with_one_name_are_both_shown() {
    let (work, forks) = ("/home/u/work/witty", "/home/u/forks/witty");
    let terms = [in_clone(idle(1), work), in_clone(idle(2), forks)];
    assert_eq!(repo_line("notes", &terms), "work/witty, forks/witty");
    // Another repo between them keeps its place and its bare name.
    let terms = [
        in_clone(idle(1), work),
        in_clone(idle(2), "/home/u/rio"),
        in_clone(idle(3), forks),
        in_clone(idle(4), work),
    ];
    assert_eq!(repo_line("notes", &terms), "work/witty, rio, forks/witty");
}

#[test]
fn a_clone_in_another_card_is_named_too() {
    let forks = in_clone(term(2, "fork", StatusView::Working), "/home/u/forks/witty");
    let v = view(vec![
        one_tab(
            1,
            "witty",
            vec![in_clone(
                term(1, "mine", StatusView::Idle),
                "/home/u/work/witty",
            )],
        ),
        one_tab(2, "witty-2", vec![forks.clone()]),
    ]);
    let both = ["work/witty \u{b7} main", "forks/witty \u{b7} main"];
    assert_eq!(repo_lines(&all_rows(&v, &[], Some(1))), both);
    // The second card hidden by the filter, then by the search.
    let idle_only = workspace_list(StateFilter::Only(StatusView::Idle));
    assert_eq!(repo_lines(&listed(&v, &idle_only)), both[..1]);
    assert_eq!(repo_lines(&listed(&v, &searched("mine"))), both[..1]);
    assert_eq!(repo_lines(&listed(&v, &searched("fork"))), both[1..]);
    // Folded.
    let mut folded = Collapsed::default();
    folded.toggle_workspace(WorkspaceId::from(2));
    let opts = workspace_list(StateFilter::All);
    assert_eq!(repo_lines(&rows(&v, &[], &opts, &folded, None, None)), both);
    // A clone only a scratch terminal is in counts too.
    let mut v = v;
    v.workspaces[1].tabs = witty_protocol::WireVec::cut(vec![]);
    v.workspaces[1].scratch_terminal = Some(forks);
    assert_eq!(repo_lines(&all_rows(&v, &[], Some(1))), [both[0], ""]);
}

#[test]
fn worktrees_of_one_repo_are_one_repo() {
    let terms = ["/src/witty", "/src/witty-feat", "/tmp/witty"]
        .map(|root| in_repo(idle(1), Some(root), "main"));
    assert_eq!(repo_line("notes", &terms), "witty");
    assert_eq!(repo_line("witty", &terms), "");
    // The same in a card each.
    let cards = terms
        .into_iter()
        .zip(1..)
        .map(|(t, id)| one_tab(id, "notes", vec![t]))
        .collect();
    assert_eq!(
        repo_lines(&all_rows(&view(cards), &[], Some(1))),
        ["witty \u{b7} main"; 3]
    );
}

#[test]
fn same_named_worktrees_get_distinct_headings() {
    let v = view(vec![one_tab(
        1,
        "witty",
        vec![
            in_repo(term(1, "one", StatusView::Idle), Some("/a/fix"), "x"),
            in_repo(term(2, "two", StatusView::Working), Some("/b/fix"), "y"),
        ],
    )]);
    assert_eq!(headings(&all_rows(&v, &[], Some(1))), ["a/fix", "b/fix"]);
    // The other one hidden by the filter, then by the search.
    let idle_only = workspace_list(StateFilter::Only(StatusView::Idle));
    assert_eq!(headings(&listed(&v, &idle_only)), ["a/fix"]);
    assert_eq!(headings(&listed(&v, &searched("two"))), ["b/fix"]);

    // Two clones, and a linked worktree of the first.
    let (work, forks) = ("/home/u/work/witty", "/home/u/forks/witty");
    let linked = in_repo_at(
        idle(3),
        &format!("{work}/.git"),
        "witty",
        Some("/home/u/work/witty-feat"),
        "feat",
    );
    let v = view(vec![
        one_tab(
            1,
            "notes",
            vec![in_clone(idle(1), work), in_clone(idle(2), forks), linked],
        ),
        // Another card's worktree is not compared with this card's.
        one_tab(2, "other", vec![in_clone(idle(4), "/tmp/witty-feat")]),
    ]);
    assert_eq!(
        headings(&all_rows(&v, &[], Some(1))),
        ["work/witty", "forks/witty", "witty-feat"]
    );
}

#[test]
fn a_heading_lists_its_worktrees_terminals_in_tab_order() {
    let v = view(vec![one_tab(
        1,
        "witty",
        vec![
            idle(1),
            in_repo(idle(2), Some("/b/fix"), "y"),
            in_repo(idle(3), Some("/a/fix"), "x"),
            in_repo(idle(4), Some("/b/fix"), "y"),
        ],
    )]);
    let r = all_rows(&v, &[], Some(1));
    assert_eq!(headings(&r), ["b/fix", "a/fix"]);
    assert_eq!(ids(&r), [2, 4, 3, 1]);
}

#[test]
fn a_bare_repos_heading_is_its_name() {
    let bare = |id| in_repo_at(idle(id), "/src/witty.git", "witty", None, "main");
    let linked = in_repo_at(idle(2), "/src/witty.git", "witty", Some("/src/fix"), "fix");
    let v = view(vec![one_tab(1, "notes", vec![bare(1), linked])]);
    assert_eq!(headings(&all_rows(&v, &[], Some(1))), ["witty", "fix"]);
}

#[test]
fn a_worktree_at_the_root_of_the_disk_has_a_heading() {
    let v = view(vec![one_tab(
        1,
        "notes",
        vec![
            in_repo_at(idle(1), "/.git", "/", Some("/"), "main"),
            in_clone(idle(2), "/src/witty"),
        ],
    )]);
    let r = all_rows(&v, &[], Some(1));
    assert_eq!(headings(&r), ["/", "witty"]);
    assert_eq!(repo_lines(&r), ["/, witty"]);
}

#[test]
fn a_checkout_and_its_git_folder_share_a_heading_text() {
    let checkout = in_clone(idle(1), "/src/witty");
    // A terminal inside `.git` is in the repository but in no worktree.
    let git_folder = in_repo_at(idle(2), "/src/witty/.git", "witty", None, "main");
    let v = view(vec![one_tab(
        1,
        "notes",
        vec![checkout.clone(), git_folder.clone()],
    )]);
    let r = all_rows(&v, &[], Some(1));
    assert_eq!(headings(&r), ["witty", "witty"]);
    assert_eq!(repo_lines(&r), ["witty"]);
    // Another clone in the card is told from both.
    let fork = in_clone(idle(3), "/forks/witty");
    let v = view(vec![one_tab(1, "notes", vec![checkout, git_folder, fork])]);
    assert_eq!(
        headings(&all_rows(&v, &[], Some(1))),
        ["src/witty", "src/witty", "forks/witty"]
    );
}
