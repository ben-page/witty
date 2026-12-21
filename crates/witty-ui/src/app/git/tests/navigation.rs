//! History navigation through real frames and simulated page arrivals.

use super::*;
use witty_protocol::review::history;

fn commit(ch: char, title: &str) -> GitCommit {
    GitCommit {
        oid: WireText::cut(ch.to_string().repeat(40)),
        subject: WireText::cut(title),
        ..GitCommit::default()
    }
}

fn ready() -> ClientApp {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().expect("workspace").clone();
    ws.tabs.try_push(tab(9)).expect("space");
    ws.active_tab = 1;
    app.show(ws);
    let view = app.git.views.get_mut(&TabId(9)).expect("Git");
    let head = commit('a', "Most recent");
    view.pending = None;
    view.receive(
        3,
        &GitQuery::Refresh,
        GitAnswer::Snapshot(Box::new(GitSnapshot {
            head: Some(head.oid.clone()),
            commits: [head, commit('b', "Earlier")].into(),
            more_commits: true,
            ..GitSnapshot::default()
        })),
    );
    app.git.serial = 3;
    app.frame(FrameIn::idle());
    app.take_sent();
    app
}

#[test]
fn waiting_for_an_older_page_never_collapses_the_graph_or_breaks_back() {
    let mut app = ready();
    let start = text(&app.frame(FrameIn::idle()), "Copy").1.top();
    click(&mut app, "Older");
    for _ in 0..3 {
        app.frame(FrameIn::idle());
    }
    let (request, query) = read_sent(&app);
    let GitQuery::History(page) = query else {
        panic!("expected history");
    };
    assert_eq!(page.offset, 128);
    app.handle(ServerMsg::GitResult {
        workspace: app.git.workspace.expect("workspace"),
        tab: TabId(9),
        request,
        answer: GitAnswer::History(Box::new(history::Page {
            commits: [commit('c', "On page two")].into(),
            request: *page,
            ..history::Page::default()
        })),
    });
    let out = app.frame(FrameIn::idle());
    let after = text(&out, "Copy").1.top();
    assert!(
        (start - after).abs() <= 1.0,
        "panel shrank from {start} to {after}"
    );
    text(&out, "On page two");
    app.take_sent();
    let back = toolbar_center(&app, "Back").unwrap();
    sidebar::point(&mut app, back, egui::PointerButton::Primary);
    text(&app.frame(FrameIn::idle()), "Most recent");
    assert_eq!(read_sent(&app).1, GitQuery::Commit(0));
}

#[test]
fn wide_history_paging_and_revision_tools_share_the_heading_row_to_the_right() {
    let mut app = ready();
    let wide = window(1280., 850.);
    let out = app.frame(FrameIn::idle().screen(wide));
    let name = text(&out, "Commits").1;
    let older = text(&out, "Older").1;
    assert!(name.right() < older.left());
    assert!(
        (older.center().y - name.center().y).abs() < 4.,
        "{older:?} {name:?}"
    );
    let title = text(&out, "Most recent").1;
    let button = text(&out, "Copy").1;
    // The first title also appears in the table. Check for the detail caption at the button.
    let matches=crate::app::test_support::shapes(&out).into_iter().any(|s|matches!(s,egui::Shape::Text(t)
        if t.galley.text()=="Most recent" && (t.galley.rect.translate(t.pos.to_vec2()).center().y-button.center().y).abs()<4.));
    assert!(matches, "{title:?} {button:?}");
}

fn assert_no_read(app: &ClientApp) {
    for message in app.take_sent() {
        assert!(!matches!(message, ClientMsg::GitRead { .. }), "{message:?}");
    }
}

#[test]
fn moved_refs_refresh_on_return_and_edits_during_refresh_get_one_trailing_check() {
    let mut app = ready();
    let ws = app.mirror.workspace().expect("workspace").clone();
    let tab = TabId(9);
    let reply = |request, answer| ServerMsg::GitResult {
        workspace: ws.id,
        tab,
        request,
        answer,
    };
    let changed = || ServerMsg::GitChanged {
        workspace: ws.id,
        tab,
        generation: 3,
    };
    let view = app.git.views.get_mut(&tab).expect("Git");
    view.pending = None;
    view.preview = Some(diff::Patch::new(String::new(), false));
    app.frame(FrameIn::idle().at(5.));
    let (request, query) = read_sent(&app);
    assert_eq!(query, GitQuery::CheckWalk);
    app.handle(reply(request, GitAnswer::Moved(true)));
    app.frame(FrameIn::idle().at(5.5));
    let mut away = ws.clone();
    away.active_tab = 0;
    app.show(away);
    app.frame(FrameIn::idle().at(7.));
    app.show(ws.clone());
    app.frame(FrameIn::idle().at(8.).focused(false));
    assert_no_read(&app);
    app.frame(FrameIn::idle().at(9.));
    let (request, query) = read_sent(&app);
    assert_eq!(query, GitQuery::Refresh);
    app.handle(changed());
    app.frame(FrameIn::idle().at(9.1));
    app.handle(changed());
    let head = commit('c', "New tip");
    app.handle(reply(
        request,
        GitAnswer::Snapshot(Box::new(GitSnapshot {
            head: Some(head.oid.clone()),
            commits: [head, commit('a', "Most recent")].into(),
            ..GitSnapshot::default()
        })),
    ));
    let out = app.frame(FrameIn::idle().at(9.6));
    text(&out, "New tip");
    assert_eq!(app.git.views[&tab].selected(), Some(GitQuery::Commit(1)));
    assert_no_read(&app);
    app.frame(FrameIn::idle().at(10.));
    let (request, query) = read_sent(&app);
    assert_eq!(query, GitQuery::CheckWalk);
    app.handle(reply(request, GitAnswer::Moved(false)));
    app.frame(FrameIn::idle().at(13.));
    assert_no_read(&app);
}
