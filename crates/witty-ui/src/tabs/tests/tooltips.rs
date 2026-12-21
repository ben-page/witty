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

#[test]
fn moving_from_the_status_marker_to_the_title_keeps_the_tooltip_wide() {
    let title = "a long title ".repeat(5);
    let title = title.trim_end();
    let mut list = tabs(&[title]);
    list[0].status = StatusView::Done;
    let mut fresh = marked_bar(&list, &[], RepoMarker::Dot);
    fresh.max_width = TAB_MAX_WIDTH_MIN;
    fresh.step(&list, Vec::new());
    let tab = fresh.rects[0];
    hover_at(&mut fresh, &list, tab.center());
    let wanted = tooltip_galley(&fresh, title);
    assert_eq!(wanted.0, 1, "the title fits the tooltip's width");

    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    bar.max_width = TAB_MAX_WIDTH_MIN;
    bar.step(&list, Vec::new());
    let tab = bar.rects[0];
    let shown = hover_at(&mut bar, &list, status_slot(tab).center());
    assert!(
        shown.iter().all(|t| !t.contains(title)),
        "the status tooltip is short: {shown:?}"
    );
    hover_at(&mut bar, &list, tab.center());
    assert_eq!(
        tooltip_galley(&bar, title),
        wanted,
        "the title tooltip is as wide as when it shows first"
    );
}

#[test]
fn a_long_status_message_wraps_at_the_tooltip_width() {
    let mut list = tabs(&["zsh"]);
    list[0].status = StatusView::NeedsYou;
    list[0].layout_mut().expect("terminal tab").nodes =
        [LayoutNode::Leaf(TerminalId::from(1))].into();
    let mut view = TerminalView::default();
    view.id = TerminalId::from(1);
    view.status = StatusView::NeedsYou;
    view.status_msg = Some(witty_protocol::WireText::cut("i".repeat(300)));
    let mut bar = marked_bar(&list, &[repo_deco()], RepoMarker::Dot);
    bar.terminals.insert(view.id, view);
    bar.step(&list, Vec::new());
    let tab = bar.rects[0];
    let label = marker(StatusView::NeedsYou).expect("a marker").label;
    // The repo marker's tooltip is short, so the area remembers a narrow one.
    hover_at(
        &mut bar,
        &list,
        repo_marker_area(tab, RepoMarker::Dot).center(),
    );
    let (_, short) = tooltip_galley(&bar, "/src/witty");
    hover_at(&mut bar, &list, status_slot(tab).center());
    let (rows, width) = tooltip_galley(&bar, label);
    let style = bar.ui.ctx.global_style();
    let inner = style.spacing.tooltip_width - egui::Frame::popup(&style).total_margin().sum().x;
    assert!(rows > 1, "a long message wraps: {rows} rows");
    assert!(
        (width - inner).abs() <= 1.0 && width > short,
        "wraps at the tooltip's width {inner}, not the earlier tooltip's {short}: {width}"
    );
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
fn away_from_its_markers_a_tabs_tooltip_is_the_tabs_own() {
    let long = "a long title ".repeat(5);
    let long = long.trim_end();
    let done = marker(StatusView::Done).expect("Done has a marker").label;
    // A tab of `title` in a repo, `status`, where the tooltip over the
    // tab's middle, off both markers, adds these texts.
    let hovered = |title: &str, status: StatusView| {
        let mut list = tabs(&[title]);
        list[0].status = status;
        let mut bar = marked_bar(&list, &[repo_deco()], RepoMarker::Dot);
        bar.max_width = TAB_MAX_WIDTH_MIN;
        bar.step(&list, Vec::new());
        let before = texts(&bar);
        let tab = bar.rects[0];
        let shown = hover_at(&mut bar, &list, tab.center());
        added(&before, shown)
    };
    for (title, status, state) in [
        (long, StatusView::Done, done),
        ("zsh", StatusView::Idle, "Idle"),
    ] {
        let shown = hovered(title, status);
        for detail in [title, state, "Workspace", "dev", "witty", "/src/witty"] {
            assert!(shown.iter().any(|t| t == detail), "{detail:?} in {shown:?}");
        }
    }
}

#[test]
fn hovering_a_clickable_branch_keeps_the_full_tab_tooltip() {
    let list = tabs(&["editor"]);
    let deco = TabDeco {
        branch: Some("main".into()),
        ..repo_deco()
    };
    let mut bar = marked_bar(&list, &[deco], RepoMarker::Dot);
    let title = bar.text_rect("editor").unwrap().center();
    let branch = bar.text_rect("main").unwrap().center();
    let before = texts(&bar);
    let details = added(&before, hover_at(&mut bar, &list, title));
    assert!(details.iter().any(|s| s == "Workspace"));
    assert!(details.iter().any(|s| s == "main"));
    assert_eq!(added(&before, hover_at(&mut bar, &list, branch)), details);
    assert_eq!(
        commands(click(&mut bar, &list, branch)),
        [Command::OpenGit(list[0].focused())]
    );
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
    for field in [
        title,
        "dev",
        "Idle",
        "witty",
        "/src/witty",
        branch,
        "Helper",
    ] {
        assert!(shown.iter().any(|s| s == field), "{field} in {shown:?}");
    }
    assert_eq!(
        commands(click(&mut bar, &ws.tabs, at)),
        [Command::SelectTab(ws.tabs[0].id)]
    );
}

#[test]
fn a_terminal_tooltip_shows_the_focused_pane_details() {
    use witty_protocol::{AgentView, ContextView, WireName, WirePath, WireText};
    let mut list = tabs(&["editor"]);
    let tab = &mut list[0];
    let id = tab.focused().unwrap();
    tab.status = StatusView::Working;
    tab.cwd = WirePath::new("/src/witty/crates");
    tab.layout_mut().unwrap().nodes =
        [LayoutNode::Leaf(TerminalId(42)), LayoutNode::Leaf(id)].into();
    let mut bar = marked_bar(&list, &[repo_deco()], RepoMarker::Dot);
    let branch = "topic/long-branch-name-with-an-important-ending";
    bar.terminals.insert(
        id,
        TerminalView {
            id,
            status: StatusView::Working,
            status_msg: Some(WireText::cut("Building")),
            context: Some(ContextView {
                worktree: WirePath::new("/src/witty"),
                branch: BranchView::Named(WireName::cut(branch)),
                ..Default::default()
            }),
            agent: Some(AgentView {
                name: WireName::cut("Helper"),
                title: Some(WireName::cut("Session A")),
                ..Default::default()
            }),
            profile: Some(WireName::cut("local")),
            ..Default::default()
        },
    );
    let at = bar.rects[0].center();
    let shown = hover_at(&mut bar, &list, at);
    for field in [
        "Pane 2 of 2",
        "Building",
        "/src/witty/crates",
        "/src/witty",
        branch,
        "Helper",
        "Session A",
        "local",
    ] {
        assert!(shown.iter().any(|s| s == field), "{field} in {shown:?}");
    }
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
