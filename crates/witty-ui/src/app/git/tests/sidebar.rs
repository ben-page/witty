//! Clicks on the actual worktree and terminal rows, including keyboard focus and renames.
//! The `browser` tests cover File Tree gestures and the dedicated File Browser tab.
//! The `menus` tests exercise commands. The `gestures` tests also cover compact layouts and interrupted clicks.
mod browser;
mod gestures;
mod menus;
use super::*;
use crate::app::test_support::{shapes, split, tabs};
use egui::{Modifiers, PointerButton};
use witty_protocol::{AgentView, ScratchView, SplitDir, TerminalView, WireName};

fn path(p: &str) -> WirePath {
    WirePath::new(p).expect("fits")
}

fn terminal(n: u64) -> TerminalView {
    TerminalView {
        id: term(n),
        context: Some(ContextView {
            worktree: Some(path("/repo")),
            ..ContextView::default()
        }),
        agent: Some(AgentView {
            name: WireName::cut("Detected agent"),
            title: Some(WireName::cut("Different session")),
            ..AgentView::default()
        }),
        ..TerminalView::default()
    }
}

fn showing(mut ws: WorkspaceView) -> ClientApp {
    let mut app = ClientApp::keyboard_on_1();
    let mut git = tab(9);
    git.title = WireName::cut("Git · repo");
    if let TabContentView::Git { source, .. } = &mut git.content {
        *source = Some(term(1));
    }
    ws.tabs.try_push(git).expect("room");
    ws.active_tab = u32::try_from(ws.tabs.len() - 1).unwrap();
    app.show(ws);
    let mut s = GitSnapshot {
        root: path("/repo"),
        repo: path("/repo/.git"),
        branch: WireText::cut("main"),
        upstream: Some((WireText::cut("origin/main"), 2, 3)),
        ..GitSnapshot::default()
    };
    s.references
        .try_push(witty_protocol::GitReference {
            kind: witty_protocol::GitRefKind::Branch,
            name: WireText::cut("topic"),
            oid: Some(WireText::cut("a".repeat(40))),
        })
        .expect("room");
    for name in ["/repo", "/linked", "/third", "/gone"] {
        s.worktrees
            .try_push(GitWorktree {
                path: path(name),
                branch: WireText::cut("feature"),
                prunable: name == "/gone",
                locked: false,
            })
            .expect("room");
    }
    app.git.views.get_mut(&TabId(9)).expect("view").receive(
        1,
        &GitQuery::Refresh,
        GitAnswer::Snapshot(Box::new(s)),
    );
    app.git.serial = 1;
    app.frame(FrameIn::idle().after(0.05));
    app.take_sent();
    app
}

pub(super) fn review() -> ClientApp {
    showing(tabs(&[(3, 1)], 0))
}

fn sidebar_title(out: &egui::FullOutput, label: &str) -> Vec<egui::Pos2> {
    let below = text(out, "Terminals").1.bottom();
    shapes(out)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(t) if t.pos.y > below && t.galley.text() == label => {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .collect()
}

pub(super) fn point(app: &mut ClientApp, pos: egui::Pos2, button: PointerButton) {
    app.frame(FrameIn::new(vec![egui::Event::PointerMoved(pos)]).after(0.03));
    for pressed in [true, false] {
        let e = crate::test_events::button(pos, button, pressed, Modifiers::NONE);
        app.frame(FrameIn::new(vec![e]).after(0.03));
    }
}

#[test]
fn a_terminal_uses_its_live_tab_title_and_keeps_its_own_focus_target() {
    let mut ws = tabs(&[(3, 1)], 0);
    ws.tabs[0].title = WireName::cut("My review");
    ws.terminals.try_push(terminal(1)).expect("room");
    let mut app = showing(ws);
    app.profiles.home = Some("/repo".into());
    click(&mut app, "Terminals");
    let out = app.frame(FrameIn::idle());
    text(&out, "main  ·  ~");
    assert_eq!(sidebar_title(&out, "My review").len(), 1);
    let mut renamed = app.mirror.workspace().cloned().expect("workspace");
    renamed.tabs[0].title = WireName::cut("Renamed review");
    app.show(renamed);
    let out = app.frame(FrameIn::idle());
    assert_eq!(sidebar_title(&out, "My review"), []);
    let positions = sidebar_title(&out, "Renamed review");
    assert_eq!(positions.len(), 1);
    // Double-clicking a row jumps straight to that terminal.
    point(&mut app, positions[0], PointerButton::Primary);
    point(&mut app, positions[0], PointerButton::Primary);
    assert!(
        app.take_sent()
            .contains(&ClientMsg::Focus { term: term(1) })
    );
}

#[test]
fn split_panes_share_the_tab_title_but_keep_separate_destinations_and_scratch_is_named() {
    let mut ws = split(SplitDir::Right, term(1), term(2));
    ws.tabs[0].title = WireName::cut("Work in progress");
    ws.scratch = Some(ScratchView {
        term: term(3),
        shown: false,
    });
    // Match by ID even if the terminal records are in a different order.
    ws.terminals = [terminal(2), terminal(1), terminal(3)].into();
    let mut app = showing(ws);
    click(&mut app, "Terminals");
    let out = app.frame(FrameIn::idle());
    let positions = sidebar_title(&out, "Work in progress");
    assert_eq!(positions.len(), 2);
    assert_eq!(sidebar_title(&out, "Scratch Terminal").len(), 1);
    // Single click selects pane 2 into the inspector without leaving the Git tab;
    // clicking Go to Terminal focuses pane 2 specifically.
    point(&mut app, positions[1], PointerButton::Primary);
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Focus { .. })),
        "single click should select for inspection before jumping"
    );
    let detail_out = app.frame(FrameIn::idle());
    text(&detail_out, "Pane 2/2");
    click(&mut app, "Focus Terminal");
    assert!(
        app.take_sent()
            .contains(&ClientMsg::Focus { term: term(2) })
    );
}

fn opens(app: &ClientApp) -> Vec<ClientMsg> {
    app.take_sent()
        .into_iter()
        .filter(|m| matches!(m, ClientMsg::OpenGit { .. }))
        .collect()
}

#[test]
fn a_double_click_opens_only_one_new_neighbor_without_switching_the_original() {
    let mut app = review();
    click(&mut app, "linked");
    assert!(
        opens(&app).is_empty(),
        "the first click must leave the original alone"
    );
    click(&mut app, "linked");
    assert!(matches!(
        opens(&app).as_slice(),
        [ClientMsg::OpenGit { another: true, .. }]
    ));
    app.frame(FrameIn::idle().after(0.6));
    assert_eq!(opens(&app), []);
}

#[test]
fn the_worktree_context_menu_can_open_in_the_next_tab() {
    let mut app = review();
    let pos = text(&app.frame(FrameIn::idle()), "linked").1.center();
    point(&mut app, pos, PointerButton::Secondary);
    assert_eq!(opens(&app), []);
    click(&mut app, "Open in Next Tab");
    assert!(matches!(
        opens(&app).as_slice(),
        [ClientMsg::OpenGit { another: true, .. }]
    ));
}

#[test]
fn tabs_lead_the_sidebar_and_the_repository_summary_stays_on_the_right() {
    let mut app = review();
    let out = app.frame(FrameIn::idle());
    let mut previous = text(&out, "Working Copy").1;
    let summary = text(&out, "origin/main   ·   2 ahead   3 behind").1;
    let nav = text(&out, "Hosting").1;
    let filter = text(&out, "Filter repository…").1;
    assert!(filter.top() - nav.bottom() >= 32., "{nav:?} {filter:?}");
    assert!(previous.right() < summary.left());
    for label in [
        "History",
        "Terminals",
        "Hosting",
        "Worktrees",
        "Branches",
        "Remotes",
        "Tags",
        "Stashes",
        "Submodules",
    ] {
        let row = text(&out, label).1;
        assert!(row.top() > previous.bottom(), "{label} above {previous:?}");
        assert!(row.right() < summary.left(), "{label} overlaps summary");
        previous = row;
    }
    click(&mut app, "Working Copy");
    assert!(app.take_sent().contains(&ClientMsg::GitPage {
        tab: TabId(9),
        page: GitPageView::Changes
    }));
    text(&app.frame(FrameIn::idle()), "Working tree clean");
    click(&mut app, "History");
    assert!(app.take_sent().contains(&ClientMsg::GitPage {
        tab: TabId(9),
        page: GitPageView::History
    }));
}

#[test]
fn a_single_click_switches_the_original_only_once_and_only_for_the_last_live_target() {
    let mut app = review();
    click(&mut app, "linked");
    click(&mut app, "third");
    assert_eq!(opens(&app), []);
    app.frame(FrameIn::idle().after(0.5));
    assert_eq!(
        opens(&app),
        vec![ClientMsg::OpenGit {
            workspace: app.git.workspace.expect("workspace"),
            target: GitOpen::Worktree {
                tab: TabId(9),
                path: path("/third")
            },
            another: false
        }]
    );
    app.frame(FrameIn::idle().after(0.5));
    assert_eq!(opens(&app), []);
    for row in ["repo", "gone · Missing"] {
        click(&mut app, row);
        app.frame(FrameIn::idle().after(0.5));
        assert_eq!(opens(&app), []);
    }
}

#[test]
fn changing_the_folder_discards_old_results_and_rechecks_only_this_tabs_recent_paths() {
    let mut app = review();
    let mut ws = app.mirror.workspace().cloned().expect("workspace");
    let git = TabId(9);
    app.git
        .views
        .get_mut(&git)
        .expect("view")
        .start(42, &GitQuery::Refresh, 0.0);
    app.handle(ServerMsg::GitResult {
        workspace: ws.id,
        tab: git,
        request: 42,
        answer: GitAnswer::Snapshot(Box::new(GitSnapshot {
            root: path("/repo"),
            branch: WireText::cut("old-branch"),
            ..GitSnapshot::default()
        })),
    });
    assert_eq!(
        app.mirror.tab_decos()[1].branch.as_deref(),
        Some("old-branch")
    );
    app.git
        .views
        .get_mut(&git)
        .expect("view")
        .start(43, &GitQuery::Refresh, 0.0);
    let target = |ws: &mut WorkspaceView, name: &str| {
        if let TabContentView::Git { folder, .. } = &mut ws.tabs[1].content {
            *folder = Some(path(name));
        }
    };
    target(&mut ws, "/linked");
    app.show(ws.clone());
    assert_ne!(
        app.mirror.tab_decos()[1].branch.as_deref(),
        Some("old-branch")
    );
    assert!(!app.git.views[&git].authorized);
    assert!(app.git.result(ws.id, git, 43, files(&["stale"])).is_none());
    assert!(app.git.views[&git].board.is_none());
    // An unrecognized path still needs approval. The prior view remains available.
    app.frame(FrameIn::idle());
    let (request, query) = read_sent(&app);
    assert_eq!(query, GitQuery::Recall);
    app.handle(ServerMsg::GitResult {
        workspace: ws.id,
        tab: git,
        request,
        answer: GitAnswer::Approval(witty_protocol::WireVec::default()),
    });
    click(&mut app, "Back to Previous Worktree");
    assert!(
        matches!(opens(&app).as_slice(),[ClientMsg::OpenGit{target:GitOpen::Worktree{tab:TabId(9),path:p},another:false,..}] if p.as_str()=="/repo")
    );
    target(&mut ws, "/repo");
    app.show(ws.clone());
    app.frame(FrameIn::idle());
    assert_eq!(read_sent(&app).1, GitQuery::Refresh);
    ws.tabs[1].id = TabId(99);
    app.show(ws);
    assert!(!app.git.views[&TabId(99)].authorized);
}

#[test]
fn selecting_a_branch_reveals_its_commit_and_an_off_page_tag_still_has_a_patch() {
    use witty_protocol::{GitRefKind, GitReference};
    let mut app = review();
    let git = TabId(9);
    let view = app.git.views.get_mut(&git).expect("view");
    let mut s = view.board.take().expect("board").data;
    let tip = WireText::cut("a".repeat(40));
    let older = WireText::cut("b".repeat(40));
    s.references = [
        GitReference {
            name: WireText::cut("feature-group/sidebar"),
            kind: GitRefKind::Branch,
            oid: Some(tip.clone()),
        },
        GitReference {
            name: WireText::cut("v1"),
            kind: GitRefKind::Tag,
            oid: Some(older),
        },
    ]
    .into();
    s.commits = [
        GitCommit {
            oid: WireText::cut("c".repeat(40)),
            subject: WireText::cut("Latest"),
            ..GitCommit::default()
        },
        GitCommit {
            oid: tip,
            subject: WireText::cut("Earlier"),
            ..GitCommit::default()
        },
    ]
    .into();
    s.more_commits = true;
    view.pending = None;
    view.receive(3, &GitQuery::Refresh, GitAnswer::Snapshot(s));
    view.switch(GitPageView::Changes);
    view.history.search = "does not match".to_owned();
    app.git.serial = 3;
    app.frame(FrameIn::idle());
    app.take_sent();
    click(&mut app, "feature-group");
    click(&mut app, "sidebar");
    let out = app.frame(FrameIn::idle());
    text(&out, "Earlier");
    let (req, query) = read_sent(&app);
    assert_eq!(query, GitQuery::Commit(1));
    let ws = app.git.workspace.expect("workspace");
    preview(&mut app, ws, req);
    click(&mut app, "Tags");
    click(&mut app, "v1");
    app.frame(FrameIn::idle());
    let (req, query) = read_sent(&app);
    assert_eq!(query, GitQuery::Reference(1));
    preview(&mut app, ws, req);
    visible_patch(&app.frame(FrameIn::idle()));
}

#[test]
fn filtering_history_from_a_sidebar_branch_uses_the_tip_in_that_snapshot() {
    let mut app = review();
    let view = app.git.views.get_mut(&TabId(9)).expect("Git");
    let mut s = view.board.take().expect("board").data;
    let tip = WireText::cut("e".repeat(40));
    s.references = [witty_protocol::GitReference {
        name: WireText::cut("feature-group/sidebar"),
        kind: witty_protocol::GitRefKind::Branch,
        oid: Some(tip.clone()),
    }]
    .into();
    s.commits = [GitCommit {
        oid: tip.clone(),
        subject: WireText::cut("Feature"),
        ..GitCommit::default()
    }]
    .into();
    view.pending = None;
    view.receive(3, &GitQuery::Refresh, GitAnswer::Snapshot(s));
    app.git.serial = 3;
    app.frame(FrameIn::idle());
    app.take_sent();
    click(&mut app, "feature-group");
    let pos = text(&app.frame(FrameIn::idle()), "sidebar").1.center();
    point(&mut app, pos, PointerButton::Secondary);
    app.frame(FrameIn::idle());
    click(&mut app, "History from here");
    app.frame(FrameIn::idle());
    assert_eq!(
        read_sent(&app).1,
        GitQuery::History(Box::new(witty_protocol::review::history::Request::branch(
            tip
        )))
    );
}

#[test]
fn worktree_rows_are_indented_like_branches_and_each_uses_one_line() {
    let mut app = review();
    let out = app.frame(FrameIn::idle());
    let linked = text(&out, "linked").1;
    let branch = text(&out, "topic").1;
    assert!((linked.left() - branch.left()).abs() < 1.0);
    let indent = linked.left() - text(&out, "Worktrees").1.left();
    assert!((10.0..=14.0).contains(&indent), "child indent {indent}");
    let step = text(&out, "third").1.top() - linked.top();
    assert!((step - 24.).abs() < 0.5, "row spacing {step}");
    let feature = text(&out, "feature").1;
    assert!((feature.center().y - text(&out, "repo").1.center().y).abs() < 1.5);
}

#[test]
fn navigation_and_toolbar_sit_on_the_git_panel_and_content_on_the_terminal_surface() {
    for name in ["crisp-dark", "crisp-light"] {
        let mut app = review();
        app.chrome = crate::chrome::chrome_colors(&witty_config::scheme(name).unwrap());
        let out = app.frame(FrameIn::idle());
        let c = &app.chrome;
        for (label, fill) in [
            ("Branches", c.git_panel),
            ("origin/main   ·   2 ahead   3 behind", c.git_panel),
            ("No commits yet", c.field),
        ] {
            let at = text(&out, label).1.center();
            assert!(
                shapes(&out).into_iter().any(
                    |s| matches!(s, egui::Shape::Rect(r) if r.fill == fill && r.rect.contains(at))
                ),
                "{name}: {label}"
            );
        }
    }
}

#[test]
fn actions_follow_the_summary_without_extra_toolbar_labels() {
    let mut app = review();
    let out = app.frame(FrameIn::idle());
    let summary = text(&out, "origin/main   ·   2 ahead   3 behind").1;
    let back = toolbar_center(&app, "Back").unwrap();
    assert!(
        back.x > summary.right() && (back.y - summary.center().y).abs() < 3.0,
        "{back:?} must follow {summary:?}"
    );
    for shape in shapes(&out) {
        if let egui::Shape::Text(t) = shape {
            assert!(!matches!(
                t.galley.text(),
                "Sidebar" | "Refresh" | "More" | "Back" | "Forward"
            ));
        }
    }
}

#[test]
fn git_sidebar_starts_at_350_and_restores_a_workspace_resize() {
    let mut app = review();
    let saved = app.saves_to_channel();
    let wide = window(1440., 850.);
    let idle = || FrameIn::idle().screen(wide);
    let sidebar = |app: &mut ClientApp| {
        let out = app.frame(idle());
        let at = text(&out, "Branches").1.center();
        shapes(&out)
            .into_iter()
            .find_map(|s| match s {
                egui::Shape::Rect(r) if r.fill == app.chrome.git_panel && r.rect.contains(at) => {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("sidebar surface")
    };
    let initial = sidebar(&mut app);
    assert!((initial.width() - 350.).abs() <= 2., "{initial:?}");
    let from = initial.right_center();
    let to = from - egui::vec2(60., 0.);
    for event in [
        egui::Event::PointerMoved(from),
        crate::test_events::primary(from, true),
        egui::Event::PointerMoved(to),
        crate::test_events::primary(to, false),
    ] {
        app.frame(FrameIn::new(vec![event]).screen(wide));
    }
    let resized = sidebar(&mut app);
    assert!((resized.width() - 290.).abs() <= 3., "{resized:?}");
    let mut restored = review();
    restored.client_state = saved
        .recv_timeout(std::time::Duration::from_secs(3))
        .expect("saved width");
    assert!((sidebar(&mut restored).width() - resized.width()).abs() <= 1.);
    // A narrow window temporarily caps the sidebar. Growing it restores the preference.
    restored.frame(FrameIn::idle().screen(window(880., 850.)));
    assert!((sidebar(&mut restored).width() - resized.width()).abs() <= 1.);
    let mut ws = tabs(&[(3, 1)], 0);
    ws.id = WorkspaceId(ws.id.0 + 1);
    let mut other = showing(ws);
    other.client_state = restored.client_state.clone();
    assert!((sidebar(&mut other).width() - initial.width()).abs() <= 1.);
}

#[test]
fn terminals_include_linked_siblings_only_and_keep_the_source() {
    let mut ws = tabs(&[(3, 1), (4, 2)], 0);
    for (id, dir) in [(1, "/linked"), (2, "/other")] {
        let mut t = terminal(id);
        t.context.as_mut().unwrap().worktree = Some(path(dir));
        ws.terminals.try_push(t).unwrap();
    }
    ws.tabs[0].title = WireName::cut("Linked shell");
    ws.tabs[1].title = WireName::cut("Other shell");
    let mut app = showing(ws);
    click(&mut app, "Terminals");
    let out = app.frame(FrameIn::idle());
    text(&out, "Linked shell");
    text(&out, "Source terminal");
    assert_eq!(sidebar_title(&out, "Other shell"), Vec::<egui::Pos2>::new());
}

#[test]
fn inspecting_a_branch_exits_hosting() {
    let mut app = review();
    let v = app.git.views.get_mut(&TabId(9)).unwrap();
    v.sidebar.hosting = true;
    v.inspect(0);
    assert!(!v.sidebar.hosting);
}
