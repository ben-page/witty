//! A terminal on an ssh host or a database: the heading it is listed under, and what its row, the search and the
//! workspace's header leave out of the local folder it was started from. The fixtures are the parent's.

use witty_protocol::{PlaceView, WireName};

use super::repo::{headings, listed, one_tab, repo_lines, searched};
use super::*;
use crate::overview::list_state::ListState;

/// `t` on the place called `label`, listed under `heading`.
fn on(mut t: OverviewTerminal, label: &str, heading: &str) -> OverviewTerminal {
    t.view.place = Some(PlaceView {
        label: WireName::cut(label),
        heading: WireName::cut(heading),
    });
    t
}

/// `t` on an ssh host. A database's heading names its client too.
fn on_host(t: OverviewTerminal, host: &str) -> OverviewTerminal {
    on(t, host, host)
}

/// `t` in the folder and worktree at `/src/app`, on the branch `main`.
fn in_app(t: OverviewTerminal) -> OverviewTerminal {
    at(
        in_named_repo(t, "app", Some("/src/app"), "main"),
        "/src/app",
    )
}

/// A terminal in a worktree, two on `build-box`, one on a database and a plain shell. All but the shell were started
/// in that worktree.
fn mixed() -> OverviewView {
    let idle = |id, title| term(id, title, StatusView::Idle);
    view(vec![one_tab(
        1,
        "ops",
        vec![
            idle(1, "zsh"),
            on_host(
                in_app(term(2, "build-box \u{b7} htop", StatusView::Working)),
                "build-box",
            ),
            in_app(idle(3, "vim")),
            on(
                in_app(idle(4, "staging \u{b7} psql")),
                "staging",
                "staging (psql)",
            ),
            on_host(in_app(idle(5, "build-box")), "build-box"),
        ],
    )])
}

/// Both groupings of `v` searched for `query`, as the terminals each lists.
fn found(v: &OverviewView, query: &str) -> [Vec<u64>; 2] {
    let status = by_status(v, &[], &status_list(query), &Collapsed::default(), None);
    [ids(&listed(v, &searched(query))), ids(&status)]
}

#[test]
fn snapshot_grouped_by_place() {
    insta::assert_snapshot!(render(&all_rows(&mixed(), &[], Some(1))));
}

#[test]
fn one_place_alone_has_no_heading() {
    let host = |id| on_host(in_app(idle(id)), "build-box");
    for (what, terms) in [
        ("one host", vec![host(1), host(2)]),
        ("one host and a plain shell", vec![host(1), idle(2)]),
        ("one worktree", vec![in_app(idle(1)), in_app(idle(2))]),
    ] {
        let r = all_rows(&view(vec![one_tab(1, "ops", terms)]), &[], Some(1));
        assert_eq!(headings(&r), Vec::<&str>::new(), "{what}");
        assert_eq!(ids(&r), [1, 2], "{what}");
    }
    // A second host is a second place, with or without a worktree.
    let two = vec![host(1), on_host(idle(2), "db-1")];
    let r = all_rows(&view(vec![one_tab(1, "ops", two)]), &[], Some(1));
    assert_eq!(headings(&r), ["build-box", "db-1"]);
}

#[test]
fn a_host_named_like_a_worktree_keeps_its_own_heading() {
    let terms = vec![in_app(idle(1)), on_host(idle(2), "app"), in_app(idle(3))];
    let r = all_rows(&view(vec![one_tab(1, "ops", terms)]), &[], Some(1));
    assert_eq!(headings(&r), ["app", "app"]);
    assert_eq!(ids(&r), [1, 3, 2]);
}

#[test]
fn a_hidden_terminal_on_another_place_still_gives_headings() {
    let terms = vec![
        in_app(idle(1)),
        on_host(term(2, "build-box", StatusView::Working), "build-box"),
    ];
    let v = view(vec![one_tab(1, "ops", terms)]);
    let idle_only = workspace_list(StateFilter::Only(StatusView::Idle));
    assert_eq!(headings(&listed(&v, &idle_only)), ["app"]);
}

#[test]
fn a_host_in_a_repo_folder_leaves_the_header_alone() {
    // Started in another repository, and one more on its branch than the local terminals have on theirs.
    let elsewhere = |id| {
        on_host(
            in_named_repo(idle(id), "tools", Some("/src/tools"), "topic"),
            "build-box",
        )
    };
    let mut v = view(vec![one_tab(
        1,
        "ops",
        vec![in_app(idle(1)), elsewhere(2), elsewhere(3)],
    )]);
    assert_eq!(
        repo_lines(&all_rows(&v, &[], Some(1))),
        ["app \u{b7} main"],
        "only the local terminal counts"
    );
    // With no local terminal in a repository the header names none.
    v.workspaces[0].tabs[0].terminals = witty_protocol::WireVec::cut(vec![idle(1), elsewhere(2)]);
    assert_eq!(repo_lines(&all_rows(&v, &[], Some(1))), [""]);
}

#[test]
fn a_host_started_in_a_clone_does_not_rename_another() {
    let clone = |id, folder: &str| {
        in_repo_at(
            idle(id),
            &format!("{folder}/.git"),
            "app",
            Some(folder),
            "main",
        )
    };
    let fork = |id| on_host(clone(id, "/forks/app"), "build-box");
    let mut v = view(vec![
        one_tab(1, "ops", vec![clone(1, "/src/app")]),
        one_tab(2, "more", vec![fork(2)]),
    ]);
    v.workspaces[1].scratch_terminal = Some(fork(3));
    assert_eq!(
        repo_lines(&all_rows(&v, &[], Some(1))),
        ["app \u{b7} main", ""]
    );
}

#[test]
fn a_remote_row_shows_no_folder_or_branch() {
    let v = view(vec![one_tab(
        1,
        "ops",
        vec![on_host(
            in_app(term(1, "build-box \u{b7} htop", StatusView::Idle)),
            "build-box",
        )],
    )]);
    let status = by_status(&v, &[], &status_list(""), &unfolded(), None);
    for r in [all_rows(&v, &[], Some(1)), status] {
        let Row::Terminal { folder, branch, .. } = row_of(&r, 1) else {
            unreachable!("a terminal's row")
        };
        assert_eq!((folder, branch), (None, None));
    }
    for local in ["main", "/src/app"] {
        assert_eq!(found(&v, local), [Vec::<u64>::new(), vec![]], "{local}");
    }
    assert_eq!(found(&v, "build-box"), [vec![1], vec![1]]);
}

#[test]
fn a_scratch_terminal_is_found_by_its_host() {
    let mut v = view(vec![one_tab(1, "ops", vec![idle(1)])]);
    v.workspaces[0].scratch_terminal = Some(on(
        term(2, "staging \u{b7} psql", StatusView::Idle),
        "staging",
        "staging (psql)",
    ));
    for query in ["Staging", "psql"] {
        assert_eq!(found(&v, query), [vec![2], vec![2]], "{query}");
    }
}

#[test]
fn a_place_heading_offers_no_git() {
    let r = all_rows(&mixed(), &[], Some(1));
    let git: Vec<_> = r
        .iter()
        .filter_map(|row| match row {
            Row::Group { label, git } => Some((label.as_str(), *git)),
            _ => None,
        })
        .collect();
    assert_eq!(
        git,
        [
            ("build-box", None),
            ("app", Some((WorkspaceId::from(1), t(3)))),
            ("staging (psql)", None),
        ]
    );
}

/// The selected terminal and the heading it is listed under.
fn selected_under(s: &ListState) -> (u64, &str) {
    let rows: Vec<&Row> = s.rows().collect();
    let i = s.selected().expect("a selection");
    let Row::Terminal { id, .. } = rows[i] else {
        panic!("a selected terminal, not {:?}", rows[i])
    };
    let heading = rows[..i].iter().rev().find_map(|row| match row {
        Row::Group { label, .. } => Some(label.as_str()),
        _ => None,
    });
    (id.0, heading.expect("a heading"))
}

#[test]
fn the_selection_follows_a_terminal_to_its_new_place() {
    let with_second = |second| {
        let last = on_host(idle(4), "db-1");
        let terms = vec![in_app(idle(1)), second, in_app(idle(3)), last];
        view(vec![one_tab(1, "ops", terms)])
    };
    let before = with_second(in_app(idle(2)));
    let after = with_second(on_host(in_app(idle(2)), "db-1"));
    let mut s = ListState::new(by_workspace(), Some(t(2)));
    let show = |s: &mut ListState, v: &OverviewView| {
        s.set_view(v.clone());
        s.refresh(&[], None);
    };
    show(&mut s, &before);
    assert_eq!(selected_under(&s), (2, "app"));
    show(&mut s, &after);
    assert_eq!(selected_under(&s), (2, "db-1"), "the place comes");
    show(&mut s, &before);
    assert_eq!(selected_under(&s), (2, "app"), "the place goes");
}
