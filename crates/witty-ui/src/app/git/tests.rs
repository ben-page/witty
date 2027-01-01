//! The `input` tests cover branch clicks and the upgrade overlay. The `sidebar` tests exercise
//! worktree and terminal navigation. The `navigation` tests check paging and selection.
//! The `editor` tests cover checked file launches. The `actions` tests cover drafts, command
//! progress and refreshes after writes. The `hosting` tests cover the Hosting view, modals
//! and offline resilience. The `terminals` tests cover the worktree Terminals list and inspector.
use super::*;
mod actions;
mod editor;
mod hosting;
mod input;
mod navigation;
mod sidebar;
mod terminals;
use witty_protocol::{GitFile, TabView, WireText};

fn tab(id: u64) -> TabView {
    TabView {
        id: TabId(id),
        content: TabContentView::Git {
            folder: WirePath::new("/repo"),
            source: None,
            page: GitPageView::Auto,
        },
        ..TabView::default()
    }
}

fn files(names: &[&str]) -> GitAnswer {
    let mut s = GitSnapshot::default();
    for name in names {
        s.files
            .try_push(GitFile {
                path: WireText::cut(*name),
                xy: *b"MM",
                original: None,
                conflict: false,
            })
            .expect("room");
    }
    GitAnswer::Snapshot(Box::new(s))
}

#[test]
fn restoration_checks_saved_trust_and_a_moved_tab_cannot_receive_a_delayed_answer() {
    let mut git = GitUi::default();
    let ws = WorkspaceView {
        tabs: [tab(1), tab(2)].into(),
        ..WorkspaceView::default()
    };
    git.reconcile(&ws);
    let view = git.views.get_mut(&TabId(1)).expect("first");
    assert_eq!(view.next_read(0.0, true), Some(GitQuery::Recall));
    view.pending = Some((7, GitQuery::Approve(WirePath::new("/repo").expect("fits"))));
    let ws = WorkspaceView {
        active_tab: 1,
        ..ws
    };
    git.reconcile(&ws);
    git.result(ws.id, TabId(1), 7, files(&["stale"]));
    assert!(git.views[&TabId(1)].board.is_none());
    assert!(git.views[&TabId(2)].board.is_none());
}

#[test]
fn a_waiting_picker_rechecks_trust_only_on_returning_to_its_tab_or_window() {
    let mut view = View::new(&tab(1)).expect("Git");
    for now in [0., 10., 20.] {
        assert_eq!(view.next_read(now, true), Some(GitQuery::Recall));
        view.start(5, &GitQuery::Recall, now);
        assert_eq!(view.next_read(now, true), None);
        view.pending = None;
        view.receive(
            5,
            &GitQuery::Recall,
            GitAnswer::Approval(witty_protocol::WireVec::default()),
        );
        assert_eq!(view.next_read(now + 1., true), None);
        assert_eq!(view.next_read(now + 8., true), None);
        if now < 1. {
            assert_eq!(view.next_read(now + 9., false), None);
        } else {
            view.leave();
        }
    }
}

#[test]
fn refresh_keeps_the_path_and_comparison_even_when_row_numbers_change() {
    let mut view = View::new(&tab(1)).expect("Git");
    view.receive(1, &GitQuery::Refresh, files(&["src", "tests"]));
    assert_eq!(view.page(), GitPageView::Changes);
    view.choose(&GitQuery::File {
        row: 1,
        staged: true,
    });
    view.receive(3, &GitQuery::Refresh, files(&["added", "src", "tests"]));
    assert_eq!(
        view.selected(),
        Some(GitQuery::File {
            row: 2,
            staged: true
        })
    );
    assert_eq!(view.next_read(1.0, true), view.selected());
    view.receive(5, &GitQuery::Refresh, files(&[]));
    assert_eq!(view.page(), GitPageView::Changes);
    assert!(view.selected().is_none());
    assert!(view.preview.is_none());
}

use crate::app::test_support::{FrameIn, term, text, window};
use witty_protocol::{ContextView, GitCommit, GitWorktree, ServerMsg};

fn click(app: &mut ClientApp, label: &str) {
    let out = app.frame(FrameIn::idle().after(0.05));
    let pos = toolbar_center(app, label).unwrap_or_else(|| text(&out, label).1.center());
    app.frame(FrameIn::new(vec![egui::Event::PointerMoved(pos)]).after(0.05));
    for pressed in [true, false] {
        app.frame(FrameIn::new(vec![crate::test_events::primary(pos, pressed)]).after(0.05));
    }
}

fn read_sent(app: &ClientApp) -> (u64, GitQuery) {
    let messages = app.take_sent();
    assert!(!messages.iter().any(|m| matches!(
        m,
        ClientMsg::Key { .. }
            | ClientMsg::Text { .. }
            | ClientMsg::Paste { .. }
            | ClientMsg::Resize { .. }
    )));
    messages
        .iter()
        .find_map(|m| match m {
            ClientMsg::GitRead { request, query, .. } => Some((*request, query.clone())),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected Git read, got {messages:?}"))
}

fn visible_patch(out: &egui::FullOutput) {
    let header = text(out, "diff --git a/file b/file").1;
    let copy = text(out, "Copy").1;
    let line = text(out, "          1   +after").1;
    assert!(
        header.left() < copy.left() && header.top() > copy.bottom(),
        "{header:?} vs {copy:?}"
    );
    assert!((line.left() - header.left()).abs() < 1.0);
    assert!(line.top() > header.bottom());
}

fn narrow_patch(app: &mut ClientApp) {
    let narrow = window(620., 550.);
    app.frame(FrameIn::idle().after(0.05).screen(narrow));
    let out = app.frame(FrameIn::idle().after(0.05).screen(narrow));
    let diff = crate::app::test_support::shapes(&out)
        .into_iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(t) if t.galley.text().ends_with("+after") => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .expect("the added line fits above the editor");
    assert!(diff.top() > text(&out, "File actions").1.bottom());
    assert!(diff.bottom() < text(&out, "Summary").1.top());
    app.frame(FrameIn::idle().after(0.05));
}

fn preview(app: &mut ClientApp, workspace: WorkspaceId, id: u64) {
    app.handle(ServerMsg::GitResult {
        workspace,
        tab: TabId(9),
        request: id,
        answer: GitAnswer::Preview {
            text: WireText::cut("diff --git a/file b/file\n@@ -1 +1 @@\n-before\n+after\n"),
            truncated: false,
        },
    });
    wait_for_patch(app);
}

fn wait_for_patch(app: &mut ClientApp) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while app.git.views[&TabId(9)].preparing.is_some() {
        // The worker takes real time, so how many frames this takes is open. None moves the window's clock: a refresh
        // that becomes due would hold back the read of the next click.
        app.frame(FrameIn::idle().after(0.0));
        assert!(
            std::time::Instant::now() < until,
            "the patch worker did not reply"
        );
        std::thread::yield_now();
    }
}

#[test]
fn the_window_opens_a_worktree_reads_both_views_and_returns_to_the_agent() {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().cloned().expect("workspace");
    app.profiles.home = Some("/repo".into());
    let root = WirePath::new("/repo").expect("path");
    let mut t = tab(9);
    if let TabContentView::Git { source, .. } = &mut t.content {
        *source = Some(term(1));
    }
    ws.tabs.try_push(t).expect("room");
    ws.terminals
        .try_push(witty_protocol::TerminalView {
            id: term(1),
            context: Some(ContextView {
                worktree: Some(root.clone()),
                ..ContextView::default()
            }),
            ..witty_protocol::TerminalView::default()
        })
        .expect("room");
    ws.active_tab = 1;
    let workspace = ws.id;
    app.show(ws);
    app.frame(FrameIn::idle().after(0.05));
    new_target(&mut app, workspace);
    text(&app.frame(FrameIn::idle()), "/repo");
    click(&mut app, "Trust and Open");
    let (id, q) = read_sent(&app);
    assert_eq!(q, GitQuery::Approve(root.clone()));
    let GitAnswer::Snapshot(mut s) = files(&["file"]) else {
        unreachable!()
    };
    s.root = root;
    s.repo = WirePath::new("/repo/.git").expect("path");
    s.branch = WireText::cut("main");
    s.commits
        .try_push(GitCommit {
            oid: WireText::cut("1234567812345678123456781234567812345678"),
            subject: WireText::cut("First commit"),
            ..GitCommit::default()
        })
        .expect("room");
    let linked = WirePath::new("/linked").expect("path");
    s.worktrees
        .try_push(GitWorktree {
            path: linked.clone(),
            branch: WireText::cut("feature"),
            prunable: false,
            locked: false,
        })
        .expect("room");
    app.handle(ServerMsg::GitResult {
        workspace,
        tab: TabId(9),
        request: id,
        answer: GitAnswer::Snapshot(s),
    });
    app.frame(FrameIn::idle().after(0.05));
    assert_eq!(app.mirror.tab_decos()[1].branch.as_deref(), Some("main"));
    let (id, q) = read_sent(&app);
    assert_eq!(
        q,
        GitQuery::File {
            row: 0,
            staged: false
        }
    );
    preview(&mut app, workspace, id);
    let out = app.frame(FrameIn::idle().after(0.05));
    visible_patch(&out);
    text(&out, "Staged   1");
    narrow_patch(&mut app);
    click(&mut app, "History");
    app.frame(FrameIn::idle().after(0.05));
    let (id, q) = read_sent(&app);
    assert_eq!(q, GitQuery::Commit(0));
    preview(&mut app, workspace, id);
    let out = app.frame(FrameIn::idle().after(0.05));
    text(&out, "First commit");
    visible_patch(&out);
    let small = app.frame(FrameIn::new(Vec::new()).screen(window(420.0, 560.0)));
    text(&small, "Show diff");
    app.frame(FrameIn::idle().after(0.05));
    text(&out, "feature");
    click(&mut app, "linked");
    app.frame(FrameIn::idle().after(0.5));
    assert!(app.take_sent().contains(&ClientMsg::OpenGit {
        workspace,
        target: GitOpen::Worktree {
            tab: TabId(9),
            path: linked
        },
        another: false
    }));
    click(&mut app, "Go to Terminal");
    assert!(
        app.take_sent()
            .contains(&ClientMsg::Focus { term: term(1) })
    );
}

#[test]
fn typing_pasting_and_confirming_a_folder_do_not_reach_the_hidden_shell() {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().cloned().expect("workspace");
    let workspace = ws.id;
    app.profiles.home = Some("/local".into());
    let mut picker = tab(9);
    picker.content = TabContentView::Git {
        folder: None,
        source: None,
        page: GitPageView::Auto,
    };
    ws.tabs.try_push(picker).expect("room");
    ws.active_tab = 1;
    app.show(ws);
    app.frame(FrameIn::idle());
    new_target(&mut app, workspace);
    click(&mut app, "~/projects/repo");
    app.frame(vec![crate::test_events::text("~/")]);
    app.frame(vec![egui::Event::Paste("folder".to_owned())]);
    app.frame(crate::test_events::tap(egui::Key::Enter));
    let sent = app.take_sent();
    assert!(
        sent.contains(&ClientMsg::OpenGit {
            workspace,
            target: GitOpen::Folder(WirePath::new("/local/folder").expect("path")),
            another: false
        }),
        "{sent:?}"
    );
    assert!(!sent.iter().any(|m| matches!(
        m,
        ClientMsg::Key { .. }
            | ClientMsg::Paste { .. }
            | ClientMsg::Text { .. }
            | ClientMsg::Resize { .. }
            | ClientMsg::GitRead { .. }
    )));
}

#[test]
fn selecting_during_refresh_waits_for_the_new_row_number() {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().cloned().expect("workspace");
    let workspace = ws.id;
    ws.tabs.try_push(tab(9)).expect("room");
    ws.active_tab = 1;
    app.show(ws);
    let view = app.git.views.get_mut(&TabId(9)).expect("view");
    view.receive(1, &GitQuery::Refresh, files(&["a", "b"]));
    app.git.serial = 1;
    app.take_sent();
    app.git_action(Action::Read(GitQuery::Refresh), 0.0);
    let (request, _) = read_sent(&app);
    app.git_action(
        Action::Read(GitQuery::File {
            row: 1,
            staged: false,
        }),
        0.1,
    );
    assert!(
        app.take_sent().is_empty(),
        "no request against the outgoing snapshot"
    );
    app.handle(ServerMsg::GitResult {
        workspace,
        tab: TabId(9),
        request,
        answer: files(&["a", "added", "b"]),
    });
    app.frame(FrameIn::idle());
    let (_, query) = read_sent(&app);
    assert_eq!(
        query,
        GitQuery::File {
            row: 2,
            staged: false
        }
    );
}

#[test]
fn idle_refresh_needs_focus_and_an_approved_board_and_retries_after_an_error() {
    let mut view = View::new(&tab(1)).expect("Git");
    assert_eq!(view.next_read(99.0, true), Some(GitQuery::Recall));
    view.start(1, &GitQuery::Refresh, 100.0);
    view.pending = None;
    view.receive(1, &GitQuery::Refresh, files(&[]));
    assert!(view.next_read(101.0, true).is_none());
    assert!(view.next_read(106.0, false).is_none());
    assert_eq!(view.next_read(107.0, true), Some(GitQuery::Refresh));
    view.start(2, &GitQuery::Refresh, 107.0);
    assert!(view.next_read(117.0, true).is_none());
    view.pending = None;
    view.receive(
        2,
        &GitQuery::Refresh,
        GitAnswer::Error {
            message: WireText::cut("git failed"),
            reconnect: false,
        },
    );
    assert_eq!(view.next_read(130.0, true), Some(GitQuery::Refresh));
    view.start(3, &GitQuery::Refresh, 131.0);
    view.pending = None;
    view.receive(3, &GitQuery::Refresh, files(&[]));
    assert!(view.next_read(132.0, false).is_none());
    assert_eq!(view.next_read(133.0, true), None);
    assert_eq!(view.next_read(136.0, true), Some(GitQuery::Refresh));
    view.leave();
    assert!(view.board.is_none());
}

fn toolbar_center(app: &ClientApp, label: &str) -> Option<egui::Pos2> {
    app.ctx
        .read_response(egui::Id::unique(("git-toolbar", TabId(9), label)))
        .map(|r| r.rect.center())
}

// The first frame also tells the hidden terminal it lost focus. Subsequent reads
// must not send any more typing or resize events to that terminal.
fn new_target(app: &mut ClientApp, workspace: WorkspaceId) {
    let reads = app
        .take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::GitRead { request, query, .. } => Some((request, query)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(request, GitQuery::Recall)] = reads.as_slice() else {
        panic!("expected just a trust lookup, got {reads:?}")
    };
    app.handle(ServerMsg::GitResult {
        workspace,
        tab: TabId(9),
        request: *request,
        answer: GitAnswer::Approval(witty_protocol::WireVec::default()),
    });
    app.frame(FrameIn::idle());
}

#[test]
fn inactive_git_tab_keeps_its_summary_only_for_the_same_checkout() {
    let mut mirror = crate::mirror::Mirror::default();
    let settings = witty_config::Settings::default();
    let mut ws = WorkspaceView {
        tabs: [tab(1), tab(2)].into(),
        ..WorkspaceView::default()
    };
    mirror.set_workspace(ws.clone(), &settings);
    let snapshot = GitSnapshot {
        branch: WireText::cut("stable"),
        ..Default::default()
    };
    mirror.git_label(TabId(1), &snapshot, &settings);
    ws.active_tab = 1;
    let away = WorkspaceView {
        id: WorkspaceId(99),
        ..Default::default()
    };
    mirror.set_workspace(away.clone(), &settings);
    mirror.set_workspace(ws.clone(), &settings);
    assert_eq!(mirror.tab_decos()[0].branch.as_deref(), Some("stable"));
    mirror.set_workspace(away, &settings);
    if let TabContentView::Git { folder, .. } = &mut ws.tabs[0].content {
        *folder = WirePath::new("/other");
    }
    mirror.set_workspace(ws, &settings);
    assert!(!mirror.git_labels.contains_key(&TabId(1)));
}
