//! Exercise editor dispatch through a fake file system and desktop.

use super::*;
use crate::app::{
    link_worker::LinkWorker,
    test_support::{FakeDesktop, FakeFiles},
};
use std::sync::Arc;
use witty_preview::{FileFacts, FileKind};
use witty_protocol::review::PathKey;

fn editor(path: &str, kind: FileKind) -> ClientApp {
    let mut app = sidebar::review();
    let files = FakeFiles::with(&[(
        path,
        Some(FileFacts {
            kind,
            mime: Some("text/plain".into()),
        }),
    )]);
    app.link_worker = LinkWorker::inline(files, Arc::new(FakeDesktop::default()));
    app.editor_env.visual = Some("nvim".into());
    let view = app.git.views.get_mut(&TabId(9)).expect("tab");
    view.pending = None;
    let GitAnswer::Snapshot(mut board) = super::files(&["file name $(false).txt"]) else {
        panic!("board");
    };
    board.root = WirePath::new("/repo").expect("root");
    view.receive(3, &GitQuery::Refresh, GitAnswer::Snapshot(board));
    app.git.serial = 3;
    let key = PathKey::status(3, 0, false);
    app.git_action(
        Action::Review(review::Intent::Editor {
            path: key,
            line: Some(27),
        }),
        0.1,
    );
    let (request, query) = read_sent(&app);
    assert_eq!(query, GitQuery::Editor(key));
    app.handle(ServerMsg::GitResult {
        workspace: app.git.workspace.expect("workspace"),
        tab: TabId(9),
        request,
        answer: GitAnswer::Editor(WirePath::new(path).expect("fits")),
    });
    app.frame(FrameIn::idle());
    app
}

#[test]
fn terminal_editor_gets_the_worktree_and_line_and_a_single_verbatim_file_argument() {
    let path = "/repo/file name $(false).txt";
    let mut app = editor(path, FileKind::Text);
    app.drain_link_worker();
    let msgs = app.take_sent();
    let (spec, place) = msgs
        .iter()
        .find_map(|m| match m {
            ClientMsg::Launch { spec, place } => Some((spec, place)),
            _ => None,
        })
        .expect("launch from Git");
    assert_eq!(*place, LaunchPlace::NewTab);
    assert_eq!(
        spec.cwd,
        LaunchCwd::Path(WirePath::new("/repo").expect("path"))
    );
    assert_eq!(
        spec.command
            .iter()
            .map(WireText::as_str)
            .collect::<Vec<_>>(),
        ["nvim", "+27", path]
    );
    assert!(!spec.shell_integration);
}

#[test]
fn the_git_editor_rejects_nontext_outside_and_parent_paths() {
    for (path, kind) in [
        ("/repo/data", FileKind::Other),
        ("/repo2/file", FileKind::Text),
        ("/repo/../outside", FileKind::Text),
    ] {
        let mut app = editor(path, kind);
        app.drain_link_worker();
        assert!(
            !app.take_sent()
                .iter()
                .any(|m| matches!(m, ClientMsg::Launch { .. }))
        );
    }
}

#[test]
fn an_editor_click_during_refresh_survives_a_reorder_but_not_a_deleted_file() {
    for (names, expected) in [(&["new", "old"][..], true), (&["new"][..], false)] {
        let mut app = sidebar::review();
        let view = app.git.views.get_mut(&TabId(9)).expect("tab");
        view.pending = None;
        view.receive(3, &GitQuery::Refresh, files(&["old"]));
        view.switch(GitPageView::Changes);
        app.git.serial = 4;
        view.start(4, &GitQuery::Refresh, 0.01);
        app.git_action(
            Action::Review(review::Intent::Editor {
                path: PathKey::status(3, 0, false),
                line: Some(4),
            }),
            0.1,
        );
        app.handle(ServerMsg::GitResult {
            workspace: app.git.workspace.expect("workspace"),
            tab: TabId(9),
            request: 4,
            answer: files(names),
        });
        app.frame(FrameIn::idle());
        let messages = app.take_sent();
        let open=messages.iter().any(|msg|matches!(msg,ClientMsg::GitRead{query:GitQuery::Editor(key),generation:4,..} if *key==PathKey::status(4,1,false)));
        assert_eq!(open, expected, "{messages:?}");
    }
}
