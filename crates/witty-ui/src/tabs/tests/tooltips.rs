//! The tab tooltips: what each shows, and the width it keeps.

use super::*;

/// The rows and width of the galley of the tooltip text that contains
/// `needle` in the last frame.
fn tooltip_galley(bar: &Bar, needle: &str) -> (usize, f32) {
    bar.shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.text().contains(needle) => {
                Some((t.galley.rows.len(), t.galley.size().x))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no text with {needle:?}: {:?}", texts(bar)))
}

/// The texts of `after` that `before` did not have: what a hover added.
fn added(before: &[String], after: Vec<String>) -> Vec<String> {
    let mut left = before.to_vec();
    after
        .into_iter()
        .filter(|t| match left.iter().position(|b| b == t) {
            Some(i) => {
                left.swap_remove(i);
                false
            }
            None => true,
        })
        .collect()
}

#[test]
fn a_renamed_agent_tab_shows_the_branch_only_in_its_full_tooltip() {
    use witty_protocol::{AgentView, ContextView, WireName, WirePath, WorkspaceView};

    let title = "Fix the build";
    let branch = "topic/long-branch-name-with-an-important-ending";
    let mut ws = WorkspaceView::default();
    ws.tabs = witty_protocol::WireVec::cut(tabs(&[title]));
    let id = ws.tabs[0].focused().unwrap();
    let term = TerminalView {
        id,
        context: Some(ContextView {
            repo: WirePath::new("/src/witty/.git").unwrap(),
            repo_name: WireName::cut("witty"),
            worktree: WirePath::new("/src/witty"),
            branch: BranchView::Named(WireName::cut(branch)),
        }),
        agent: Some(AgentView {
            name: WireName::cut("Helper"),
            title: Some(WireName::cut(title)),
            ..Default::default()
        }),
        ..Default::default()
    };
    ws.terminals = [term.clone()].into();
    let mut decos = Vec::new();
    ws.tabs[0].custom_title = true;
    crate::context::tab_decos(&ws, &[TINT; 16], false, &mut decos);
    let mut bar = marked_bar(&ws.tabs, &decos, RepoMarker::Dot);
    bar.terminals.insert(id, term);
    bar.step(&ws.tabs, Vec::new());
    assert_eq!(bar.cache.branches[0], "");
    let at = bar.text_rect(title).unwrap().center();
    let before = texts(&bar);
    let shown = added(&before, hover_at(&mut bar, &ws.tabs, at));
    for field in [title, "dev", "Idle", "/src/witty", branch, "Helper"] {
        assert!(shown.iter().any(|s| s == field), "{field} in {shown:?}");
    }
    assert_eq!(
        commands(click(&mut bar, &ws.tabs, at)),
        [Command::SelectTab(ws.tabs[0].id)]
    );
}

#[test]
fn a_git_tooltip_shows_snapshot_details_without_repeating_the_worktree() {
    use witty_protocol::{GitPageView, GitSnapshot, TabContentView, WirePath, WireText};
    let mut list = tabs(&["Git · repo"]);
    let root = WirePath::new("/src/repo").unwrap();
    list[0].content = TabContentView::Git {
        folder: Some(root.clone()),
        source: None,
        page: GitPageView::History,
    };
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    let data = GitSnapshot {
        root,
        repo: WirePath::new("/src/repo/.git").unwrap(),
        head: Some(WireText::cut("1234567")),
        branch: WireText::cut("release"),
        upstream: Some((WireText::cut("origin/release"), 1, 2)),
        ..Default::default()
    };
    bar.git.insert(list[0].id, GitDetails::from(&data));
    let at = bar.rects[0].center();
    let shown = hover_at(&mut bar, &list, at);
    for field in [
        "Git · repo",
        "dev",
        "/src/repo",
        "Working tree clean",
        "release",
        "origin/release · 1 ahead · 2 behind",
        "1234567",
    ] {
        assert_eq!(
            shown.iter().filter(|s| s.as_str() == field).count(),
            1,
            "{field} in {shown:?}"
        );
    }
}

#[test]
fn inactive_git_tab_uses_full_terminal_context_before_its_first_snapshot() {
    use witty_protocol::{ContextView, GitPageView, TabContentView, WireName, WirePath};
    let mut list = tabs(&["shell", "Git · repo"]);
    let folder = WirePath::new("/src/repo");
    list[1].content = TabContentView::Git {
        folder: folder.clone(),
        source: None,
        page: GitPageView::History,
    };
    let branch = "topic/a-branch-with-a-long-and-distinctive-ending";
    let mut bar = marked_bar(
        &list,
        &[
            TabDeco::default(),
            TabDeco {
                branch: Some(crate::context::short_branch(branch)),
                ..Default::default()
            },
        ],
        RepoMarker::Dot,
    );
    let id = list[0].focused().unwrap();
    bar.terminals.insert(
        id,
        TerminalView {
            id,
            context: Some(ContextView {
                repo: WirePath::new("/src/repo/.git").unwrap(),
                repo_name: WireName::cut("repo"),
                worktree: folder,
                branch: BranchView::Named(WireName::cut(branch)),
            }),
            ..Default::default()
        },
    );
    let at = bar.rects[1].center();
    let shown = hover_at(&mut bar, &list, at);
    for field in ["Worktree", "/src/repo", "/src/repo/.git", branch] {
        assert!(shown.iter().any(|s| s == field), "{field} in {shown:?}");
    }
}

#[test]
fn a_git_tabs_repo_marker_keeps_the_full_checkout_details() {
    use witty_protocol::{GitPageView, GitSnapshot, TabContentView, WirePath, WireText};
    let mut list = tabs(&["shell", "Git · witty"]);
    let root = WirePath::new("/src/witty").unwrap();
    list[1].content = TabContentView::Git {
        folder: Some(root.clone()),
        source: None,
        page: GitPageView::History,
    };
    let data = GitSnapshot {
        root,
        branch: WireText::cut("release"),
        ..Default::default()
    };
    for marker in [RepoMarker::Dot, RepoMarker::Underline] {
        let mut bar = marked_bar(&list, &[TabDeco::default(), repo_deco()], marker);
        bar.git.insert(list[1].id, GitDetails::from(&data));
        let at = repo_marker_area(bar.rects[1], marker).center();
        let shown = hover_at(&mut bar, &list, at);
        assert!(shown.iter().any(|s| s == "Working tree clean"), "{shown:?}");
    }
}

/// A pane in `folder` of a worktree at `root`, on `branch`.
fn pane(id: u64, title: &str, folder: &str, root: &str, branch: &str) -> TerminalView {
    use witty_protocol::{ContextView, WireName, WirePath};
    TerminalView {
        id: TerminalId(id),
        title: WireName::cut(title),
        cwd: WirePath::new(folder),
        context: Some(ContextView {
            repo: WirePath::new("/src/witty/.git").unwrap(),
            repo_name: WireName::cut("witty"),
            worktree: WirePath::new(root),
            branch: BranchView::Named(WireName::cut(branch)),
        }),
        ..Default::default()
    }
}

/// One tab titled after the first of `panes`, side by side, the last with focus.
fn split_tab(panes: &[TerminalView]) -> Vec<TabView> {
    let mut list = tabs(&[panes[0].title.as_str()]);
    let leaves = panes.iter().map(|p| LayoutNode::Leaf(p.id)).collect();
    list[0].content = witty_protocol::TabContentView::Terminals {
        layout: witty_protocol::LayoutView {
            nodes: witty_protocol::WireVec::cut(leaves),
        },
        focused: panes.last().expect("a pane").id,
    };
    list
}

/// What resting the pointer at `at` adds to the last frame's texts, and where the added texts are.
fn tip_at(bar: &mut Bar, list: &[TabView], at: egui::Pos2) -> (Vec<String>, Rect) {
    hover_at(bar, list, pos2(700.0, 390.0));
    let before = texts(bar);
    let shown = added(&before, hover_at(bar, list, at));
    (shown, tip_rect(bar))
}

/// Where the texts below the tab bar are.
fn tip_rect(bar: &Bar) -> Rect {
    bar.shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.pos.y > bar.height => {
                Some(Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
        .fold(Rect::NOTHING, Rect::union)
}

#[test]
fn every_part_of_a_tab_shows_the_same_full_tooltip() {
    let term = pane(
        0,
        "Fix the build",
        "/src/witty/crates",
        "/src/witty",
        "main",
    );
    let mut list = split_tab(std::slice::from_ref(&term));
    list[0].status = StatusView::Done;
    let done = marker(StatusView::Done).expect("Done has a marker").label;
    let deco = TabDeco {
        branch: Some("main".into()),
        ..repo_deco()
    };
    for repo_marker in [RepoMarker::Dot, RepoMarker::Underline] {
        let mut bar = marked_bar(&list, std::slice::from_ref(&deco), repo_marker);
        bar.terminals.insert(term.id, term.clone());
        bar.step(&list, Vec::new());
        let tab = bar.rects[0];
        let title = bar.text_in(tab, "Fix the build").center();
        let (full, _) = tip_at(&mut bar, &list, title);
        let want = [
            "Fix the build",
            done,
            "dev",
            "/src/witty/crates",
            "Worktree /src/witty",
            "main",
        ];
        for text in want {
            assert!(full.iter().any(|t| t == text), "{text:?} in {full:?}");
        }
        for (part, at) in [
            ("status", status_slot(tab).center()),
            ("branch", bar.text_in(tab, "main").center()),
            ("repo", repo_marker_area(tab, repo_marker).center()),
            ("bottom edge", tab.center_bottom() - vec2(0.0, 2.0)),
            ("close", close_rect(tab).center()),
        ] {
            assert_eq!(
                tip_at(&mut bar, &list, at).0,
                full,
                "{repo_marker:?}: over the {part}"
            );
        }
    }
}

#[test]
fn details_that_arrive_while_a_new_tabs_tooltip_shows_get_their_room() {
    let list = tabs(&["zsh"]);
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    let at = bar.rects[0].center();
    let (first, narrow) = tip_at(&mut bar, &list, at);
    assert_eq!(first, ["Idle", "zsh", "dev"]);
    let folder = "/home/someone/projects/witty-tab-tooltips/crates";
    let root = "/home/someone/projects/witty-tab-tooltips";
    let term = pane(0, "zsh", folder, root, "plan/tab-tooltips");
    bar.terminals.insert(term.id, term);
    for _ in 0..5 {
        bar.step(&list, Vec::new());
    }
    assert_eq!(
        tooltip_galley(&bar, folder).0,
        1,
        "the folder is on one line"
    );
    let grown = tip_rect(&bar);
    assert!(grown.width() > narrow.width());
    let (_, reopened) = tip_at(&mut bar, &list, at);
    assert_eq!(grown, reopened, "as if it had opened with them");
    assert!(!bar.ui.ctx.has_requested_repaint(), "it settles");
}

#[test]
fn folders_under_home_are_shortened() {
    let list = tabs(&["zsh"]);
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    bar.home = Some("/home/someone");
    let term = pane(
        0,
        "zsh",
        "/home/someone/witty/crates",
        "/home/someone/witty",
        "main",
    );
    bar.terminals.insert(term.id, term);
    let at = bar.rects[0].center();
    let (shown, _) = tip_at(&mut bar, &list, at);
    assert_eq!(
        shown,
        [
            "Idle",
            "zsh",
            "dev",
            "~/witty/crates",
            "Worktree ~/witty",
            "main"
        ]
    );
}

#[test]
fn a_tooltip_that_grows_at_the_windows_edge_stays_in_the_window() {
    let list = tabs(&[
        "a tab with a long title",
        "another long title",
        "the third title",
        "zsh",
    ]);
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    let at = bar.rects[3].center();
    tip_at(&mut bar, &list, at);
    let folder =
        "/home/someone/projects/a-long-folder-name/of-a-long-project/crates/with-a-long-name";
    let term = pane(0, "zsh", folder, folder, "main");
    bar.terminals.insert(term.id, term);
    for _ in 0..5 {
        bar.step(&list, Vec::new());
    }
    let tip = tip_rect(&bar);
    assert!(tip.right() <= bar.ui.screen.x, "{tip:?}");
}

#[test]
fn a_long_status_message_wraps_at_the_tooltip_width() {
    let mut term = pane(0, "zsh", "/src/witty", "/src/witty", "main");
    term.status = StatusView::NeedsYou;
    term.status_msg = Some(witty_protocol::WireText::cut("i".repeat(300)));
    let list = split_tab(std::slice::from_ref(&term));
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    bar.terminals.insert(term.id, term);
    let at = bar.rects[0].center();
    tip_at(&mut bar, &list, at);
    let (rows, width) = tooltip_galley(&bar, "iii");
    let style = bar.ui.ctx.global_style();
    let inner = style.spacing.tooltip_width - egui::Frame::popup(&style).total_margin().sum().x;
    assert!(rows > 1, "a long message wraps: {rows} rows");
    assert!((inner - 8.0..=inner).contains(&width), "{width} of {inner}");
}

#[test]
fn clicking_the_branch_selects_the_tab() {
    let list = tabs(&["editor"]);
    let deco = TabDeco {
        branch: Some("main".into()),
        ..repo_deco()
    };
    let mut bar = marked_bar(&list, &[deco], RepoMarker::Dot);
    let branch = bar.text_rect("main").unwrap().center();
    assert_eq!(
        commands(click(&mut bar, &list, branch)),
        [Command::SelectTab(list[0].id)]
    );
}

#[test]
fn a_split_tabs_tooltip_lists_every_pane() {
    use witty_protocol::{AgentView, WireName, WireText};
    let mut first = pane(1, "Fix the build", "/src/witty", "/src/witty", "main");
    first.status = StatusView::Working;
    first.status_msg = Some(WireText::cut("Running tests"));
    first.agent = Some(AgentView {
        name: WireName::cut("Helper"),
        title: Some(WireName::cut("Fix the build")),
        ..Default::default()
    });
    let mut second = pane(2, "zsh", "/src/wt/crates", "/src/wt", "topic/tooltips");
    second.profile = Some(WireName::cut("Notes"));
    let list = split_tab(&[first.clone(), second.clone()]);
    let mut bar = marked_bar(&list, &[repo_deco()], RepoMarker::Dot);
    bar.terminals
        .extend([(first.id, first), (second.id, second)]);
    let at = bar.rects[0].center();
    let (shown, _) = tip_at(&mut bar, &list, at);
    let working = marker(StatusView::Working).expect("a marker").label;
    assert_eq!(
        shown,
        [
            "Fix the build",
            "dev · 2 panes",
            working,
            "Fix the build",
            "Helper · Running tests",
            "/src/witty",
            "main",
            "Idle",
            "zsh · focused",
            "/src/wt/crates",
            "Worktree /src/wt",
            "topic/tooltips",
            "Profile Notes",
        ]
    );
}

#[test]
fn a_pane_whose_agent_asks_needs_you_in_the_tooltip() {
    use witty_protocol::{AgentView, WireName};
    let mut first = pane(1, "Dashboards", "/src/witty", "/src/witty", "main");
    first.status = StatusView::Working;
    let mut agent = AgentView::default();
    agent.messages.asking = Some(WireName::cut("Price API"));
    first.agent = Some(agent);
    let second = pane(2, "zsh", "/src/witty", "/src/witty", "main");
    let list = split_tab(&[first.clone(), second.clone()]);
    let mut bar = marked_bar(&list, &[repo_deco()], RepoMarker::Dot);
    bar.terminals
        .extend([(first.id, first), (second.id, second)]);
    let at = bar.rects[0].center();
    let (shown, _) = tip_at(&mut bar, &list, at);
    let [needs, working] = [StatusView::NeedsYou, StatusView::Working]
        .map(|s| marker(s).expect("a marker").label.to_owned());
    assert!(shown.contains(&needs), "{shown:?}");
    assert!(!shown.contains(&working), "{shown:?}");
}

#[test]
fn panes_that_do_not_fit_the_window_are_counted() {
    let panes: Vec<_> = (1..=30)
        .map(|i| pane(i, &format!("pane {i}"), "/src/witty", "/src/witty", "main"))
        .collect();
    let list = split_tab(&panes);
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    bar.terminals.extend(panes.into_iter().map(|p| (p.id, p)));
    let at = bar.rects[0].center();
    let (shown, tip) = tip_at(&mut bar, &list, at);
    // The heading is the first pane's title too.
    let listed = shown.iter().filter(|t| t.starts_with("pane ")).count() - 1;
    assert!(listed > 1, "{shown:?}");
    assert_eq!(shown.last(), Some(&format!("+{} more panes", 30 - listed)));
    assert!(tip.bottom() <= bar.ui.screen.y, "{tip:?}");
}

#[test]
fn a_renamed_tabs_tooltip_names_its_panes_own_title() {
    let term = pane(0, "vim", "/src/witty", "/src/witty", "main");
    let mut list = split_tab(std::slice::from_ref(&term));
    list[0].title = witty_protocol::WireName::cut("editor");
    list[0].custom_title = true;
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    bar.terminals.insert(term.id, term);
    let at = bar.rects[0].center();
    let (shown, _) = tip_at(&mut bar, &list, at);
    assert_eq!(
        shown,
        ["Idle", "editor", "dev", "vim", "/src/witty", "main"]
    );
}

/// `pane` with a program in front that works on the place called `label`, listed under `heading`.
fn connected(mut pane: TerminalView, label: &str, heading: &str) -> TerminalView {
    pane.place = Some(witty_protocol::PlaceView {
        label: witty_protocol::WireName::cut(label),
        heading: witty_protocol::WireName::cut(heading),
    });
    pane
}

#[test]
fn a_connected_tabs_tooltip_names_the_place_instead_of_the_local_folder() {
    use witty_protocol::{AgentView, WireName, WireText};
    let title = "staging \u{b7} psql";
    let local = pane(0, title, "/src/app/crates", "/src/app", "main");
    let mut term = connected(local, "staging", "staging (psql)");
    term.agent = Some(AgentView {
        name: WireName::cut("Helper"),
        ..Default::default()
    });
    term.status_msg = Some(WireText::cut("Running tests"));
    term.profile = Some(WireName::cut("Notes"));
    let list = split_tab(std::slice::from_ref(&term));
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    bar.terminals.insert(term.id, term);
    let at = bar.rects[0].center();
    let (shown, _) = tip_at(&mut bar, &list, at);
    assert_eq!(
        shown,
        [
            "Idle",
            title,
            "dev",
            "Helper \u{b7} Running tests",
            "Connected to staging (psql)",
            "Profile Notes",
        ]
    );
}

#[test]
fn a_split_tabs_tooltip_names_each_panes_place() {
    let remote = connected(
        pane(1, "build-box", "/src/app/crates", "/src/app", "main"),
        "build-box",
        "build-box",
    );
    let local = pane(2, "zsh", "/src/app", "/src/app", "main");
    let list = split_tab(&[remote.clone(), local.clone()]);
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    bar.terminals
        .extend([(remote.id, remote), (local.id, local)]);
    let at = bar.rects[0].center();
    let (shown, _) = tip_at(&mut bar, &list, at);
    assert_eq!(
        shown,
        [
            "build-box",
            "dev \u{b7} 2 panes",
            "Idle",
            "build-box",
            "Connected to build-box",
            "Idle",
            "zsh \u{b7} focused",
            "/src/app",
            "main",
        ]
    );
}
