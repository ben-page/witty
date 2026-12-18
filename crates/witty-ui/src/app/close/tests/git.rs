//! Close warnings cannot replace the server's program and scratch checks.

use super::{
    ClientApp, ClientMsg, Command, Dialog, FrameIn, TabId, asks, confirm, sent_by, tabs, three_tabs,
};
use crate::command::WorkspaceChoice;
use witty_protocol::{GitPageView, TabContentView, WirePath};

const GIT: TabId = TabId(11);

fn window(dirty: bool, running: bool) -> ClientApp {
    let mut app = three_tabs();
    let mut ws = app.mirror.workspace().unwrap().clone();
    ws.tabs[1].content = TabContentView::Git {
        folder: WirePath::new("/test"),
        source: None,
        page: GitPageView::Changes,
    };
    ws.active_tab = 1;
    app.show(ws);
    app.git.test_risks(GIT, dirty, running);
    app.take_sent();
    app
}

fn text(app: &ClientApp) -> &str {
    let Some(Dialog::Confirm { text, .. }) = app.dialog.as_ref() else {
        panic!("a confirmation is required")
    };
    text
}

#[test]
fn unsent_git_text_can_cancel_a_close_and_never_appears_in_the_warning() {
    let mut app = window(true, false);
    assert_eq!(sent_by(&mut app, Command::CloseTab(GIT)), []);
    assert!(text(&app).contains("unsent Git"));
    assert!(!text(&app).contains("private draft"));
    app.close_dialog();
    assert!(app.git.risks(Some(&[GIT])).0);
    assert_eq!(app.take_sent(), []);
    app.run(Command::CloseTab(GIT));
    assert_eq!(
        confirm(&mut app),
        [ClientMsg::CloseUnlessRunning(tabs(&[11]))]
    );
    app.deliver(asks(tabs(&[11]), false, true));
    assert!(text(&app).contains("Scratch Terminal"));
    assert_eq!(confirm(&mut app), [ClientMsg::CloseTab { tab: GIT }]);
}

#[test]
fn close_others_and_move_target_only_the_affected_git_tabs() {
    let mut app = window(false, true);
    assert_eq!(
        sent_by(&mut app, Command::CloseOtherTabs(GIT)),
        [ClientMsg::CloseUnlessRunning(tabs(&[0, 12]))]
    );
    assert_eq!(sent_by(&mut app, Command::CloseOtherTabs(TabId(0))), []);
    assert!(text(&app).contains("Git operation"));
    app.close_dialog();
    assert_eq!(sent_by(&mut app, Command::MoveTabToNewWindow(GIT)), []);
    assert_eq!(
        confirm(&mut app),
        [ClientMsg::MoveTabToNewWindow { tab: GIT }]
    );
    assert_eq!(
        sent_by(
            &mut app,
            Command::MoveTabToWorkspace(GIT, WorkspaceChoice::New)
        ),
        []
    );
    assert!(text(&app).contains("Git operation"));
    app.close_dialog();
    assert_ne!(sent_by(&mut app, Command::SelectTab(TabId(0))), []);
    assert!(!app.dialog.is_open());
}

#[test]
fn moving_a_workspace_reviews_only_its_own_git_drafts_and_operations() {
    for (dirty, running) in [(true, false), (false, true), (false, false)] {
        let mut app = window(dirty, running);
        app.settings.get_mut().workspaces.window_mode = witty_config::WindowMode::Switcher;
        let workspace = app.mirror.workspace().unwrap().id;
        let send = Command::MoveWorkspace(workspace, true);
        let msg = ClientMsg::MoveWorkspace {
            workspace,
            new_window: true,
        };
        if dirty || running {
            assert_eq!(sent_by(&mut app, send), []);
            assert!(text(&app).contains("workspace"));
            assert_eq!(text(&app).contains("unsent Git"), dirty);
            assert_eq!(text(&app).contains("Git operation"), running);
            app.close_dialog();
            assert_eq!(app.git.workspace_risks(workspace), (dirty, running));
            assert_eq!(sent_by(&mut app, send), []);
            assert_eq!(confirm(&mut app), [msg]);
        } else {
            assert_eq!(sent_by(&mut app, send), [msg]);
            assert!(!app.dialog.is_open());
        }
    }
}

#[test]
fn an_incoming_git_workspace_warns_without_disclosing_another_windows_drafts() {
    use witty_protocol::{WindowId, WorkspaceId, WorkspaceSummary};
    let mut app = window(false, false);
    app.settings.get_mut().workspaces.window_mode = witty_config::WindowMode::Switcher;
    let workspace = WorkspaceId::from(147);
    for git in [false, true] {
        app.set_workspaces(vec![WorkspaceSummary {
            id: workspace,
            owner: Some(WindowId::from(9)),
            has_git: git,
            ..WorkspaceSummary::default()
        }]);
        let messages = sent_by(&mut app, Command::MoveWorkspace(workspace, false));
        let msg = ClientMsg::MoveWorkspace {
            workspace,
            new_window: false,
        };
        if git {
            assert_eq!(messages, []);
            assert!(text(&app).contains("other window"));
            assert!(text(&app).contains("Git drafts"));
            assert_eq!(confirm(&mut app), [msg]);
        } else {
            assert_eq!(messages, [msg]);
        }
    }
}

#[test]
fn moving_a_workspace_clears_former_drafts_only_after_ownership_changes() {
    use witty_protocol::{WindowId, WorkspaceId, WorkspaceSummary};
    let mut app = window(true, false);
    let mut other = app.mirror.workspace().unwrap().clone();
    let previous = other.id;
    other.id = WorkspaceId::from(99);
    let current = other.id;
    other.tabs = [other.tabs[0].clone()].into();
    other.active_tab = 0;
    app.show(other);
    let item = |id, owner: u64| WorkspaceSummary {
        id,
        shown: id == current,
        owner: Some(WindowId::from(owner)),
        has_git: id == previous,
        ..WorkspaceSummary::default()
    };
    app.set_workspaces(vec![item(current, 2), item(previous, 2)]);
    assert!(app.git.workspace_risks(previous).0);
    // A newer list can arrive while the former workspace is still on screen.
    // Its new owner must not cause parked drafts in this window to disappear.
    app.set_workspaces(vec![item(current, 3), item(previous, 2)]);
    assert!(app.git.workspace_risks(previous).0);
    app.set_workspaces(vec![item(current, 2), item(previous, 3)]);
    assert!(!app.git.workspace_risks(previous).0);
}

#[test]
fn native_and_command_window_close_confirm_once_and_detach_exactly_once() {
    for native in [true, false] {
        let mut app = window(true, true);
        if native {
            let frame = app.frame(FrameIn::idle().closing());
            assert!(
                frame.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&egui::ViewportCommand::CancelClose)
            );
        } else {
            app.run(Command::CloseWindow);
        }
        assert!(text(&app).contains("unsent Git"));
        assert!(text(&app).contains("Git operation"));
        assert!(!app.take_sent().contains(&ClientMsg::Detach));
        let messages = confirm(&mut app);
        assert_eq!(
            messages
                .into_iter()
                .filter(|m| *m == ClientMsg::Detach)
                .count(),
            1
        );
        let frame = app.frame(FrameIn::idle().closing());
        assert!(
            !frame.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::CancelClose)
        );
        eframe::App::on_exit(&mut app);
        assert!(!app.take_sent().contains(&ClientMsg::Detach));
    }
}

#[test]
fn existing_end_workspace_and_quit_questions_include_both_git_consequences() {
    let mut app = window(true, true);
    let workspace = app.mirror.workspace().unwrap().id;
    for cmd in [Command::EndWorkspace(workspace), Command::QuitAll] {
        assert_eq!(sent_by(&mut app, cmd), []);
        let message = text(&app);
        assert!(
            message.contains("unsent Git") && message.contains("Git operation"),
            "{message}"
        );
        app.close_dialog();
    }
}

#[test]
fn already_open_dialog_cannot_accidentally_authorize_a_window_close() {
    let mut app = window(true, false);
    app.run(Command::ShowAbout);
    let frame = app.frame(FrameIn::idle().closing());
    assert!(
        frame.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::CancelClose)
    );
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::About)));
    assert!(!app.take_sent().contains(&ClientMsg::Detach));
}

#[test]
fn switches_preserve_drafts_and_inactive_workspace_warnings_are_scoped() {
    use crate::app::Confirmed;
    use witty_protocol::WorkspaceId;

    let mut app = window(true, false);
    let mut ws = app.mirror.workspace().unwrap().clone();
    let saved = ws.id;
    ws.id = WorkspaceId::from(723);
    ws.tabs = [ws.tabs[2].clone()].into();
    ws.active_tab = 0;
    app.show(ws);
    assert!(!app.dialog.is_open());
    for (workspace, dirty) in [(WorkspaceId::from(780), false), (saved, true)] {
        app.open_dialog(Dialog::Confirm {
            text: "End this workspace?".into(),
            ok: "End",
            then: Confirmed::Send(vec![ClientMsg::EndWorkspace { workspace }]),
        });
        assert_eq!(text(&app).contains("unsent Git"), dirty);
        app.close_dialog();
    }
    for cmd in [
        Command::CloseTab(TabId(12)),
        Command::CloseTerminal(super::term(12)),
    ] {
        assert_eq!(sent_by(&mut app, cmd), []);
        assert!(text(&app).contains("unsent Git"));
        app.close_dialog();
    }
}

#[test]
fn reconnect_and_dismiss_preserve_the_banner_semantics() {
    use crate::banner::BannerAction;

    let mut app = window(true, false);
    app.banner_clicked(BannerAction::Reconnect, true, false);
    assert!(text(&app).contains("unsent Git"));
    app.close_dialog();
    app.later(false);
    assert!(!app.dialog.is_open());
    app.later(true);
    assert!(text(&app).contains("unsent Git"));
    assert!(!confirm(&mut app).contains(&ClientMsg::Detach));
    assert!(app.life.detached());
}

#[test]
fn expired_drag_cannot_move_a_dirty_tab_to_an_unintended_window() {
    for (dirty, running) in [(true, false), (false, true)] {
        let mut app = window(dirty, running);
        app.move_reviewed(ClientMsg::DropTabOutside { tab: GIT });
        assert_eq!(app.take_sent(), []);
        assert!(!app.dialog.is_open());
        assert!(super::notice(&app).is_some_and(|note| note.contains("Move to Workspace")));
        app.move_reviewed(ClientMsg::DropTabOutside { tab: TabId(12) });
        assert_eq!(
            app.take_sent(),
            [ClientMsg::DropTabOutside { tab: TabId(12) }]
        );
    }
}
