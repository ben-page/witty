use egui::{PointerButton, Pos2};
use std::sync::Arc;
use std::time::{Duration, Instant};
use witty_core::{CatalogRequest, WorkspaceCatalog};
use witty_preview::{FileFacts, FileKind};
use witty_protocol::{AttachTo, ClientMsg, WireName, WirePath, WorkspaceSummary};

use crate::app::tab_bar_tests::with_tabs;
use crate::app::test_support::{AREA, FakeFiles, FrameIn, text};
use crate::app::{ClientApp, Dialog};
use crate::command::Command;

fn manager() -> (ClientApp, crossbeam_channel::Receiver<CatalogRequest>) {
    let mut app = with_tabs(&[(1, 1)]);
    let (tx, rx) = crossbeam_channel::unbounded();
    app.catalog = Arc::new(move |request| {
        tx.send(request).unwrap();
        Ok(WorkspaceCatalog {
            roots: vec!["/src".into()],
            folders: ["/src/project".to_owned(), "/notes".to_owned()].into(),
            ..Default::default()
        })
    });
    app.files = FakeFiles::with(&[(
        "/notes",
        Some(FileFacts {
            kind: FileKind::Folder,
            mime: None,
        }),
    )]);
    app.run(Command::WorkspaceManager);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        CatalogRequest::Load
    );
    (app, rx)
}

fn at(app: &mut ClientApp, name: &str) -> Pos2 {
    let start = Instant::now();
    loop {
        app.frame(FrameIn::idle());
        if matches!(app.dialog.as_ref(), Some(Dialog::WorkspaceManager(m)) if !m.busy()) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    text(&app.show_dialog(AREA, 5, vec![]), name).1.center()
}

#[test]
fn right_click_a_root_to_rescan_and_hide_a_workspace_without_ending_it() {
    let (mut app, rx) = manager();
    for (label, choice, request) in [
        (
            "/src",
            "Rescan directory",
            CatalogRequest::Rescan(Some("/src".into())),
        ),
        (
            "notes",
            "Remove from manager",
            CatalogRequest::HideFolder("/notes".into()),
        ),
    ] {
        let row = at(&mut app, label);
        app.move_to(row);
        for pressed in [true, false] {
            let event = crate::test_events::button(
                row,
                PointerButton::Secondary,
                pressed,
                egui::Modifiers::NONE,
            );
            app.frame(FrameIn::new(vec![event]).after(0.1));
        }
        let action = at(&mut app, choice);
        app.click_dialog(action);
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), request);
    }
    assert!(
        !app.take_sent()
            .iter()
            .any(|msg| matches!(msg, ClientMsg::EndWorkspace { .. }))
    );
}

#[test]
fn opening_a_running_folder_reuses_its_workspace_after_the_list_changes() {
    let (mut app, _) = manager();
    app.set_workspaces(vec![WorkspaceSummary {
        id: 5.into(),
        name: WireName::cut("My project"),
        directory: WirePath::new("/src/project"),
        ..Default::default()
    }]);
    let row = at(&mut app, "My project");
    app.click_dialog(row);
    assert!(app.take_sent().contains(&ClientMsg::SwitchWorkspace {
        to: AttachTo::Workspace(5.into()),
        launch: None
    }));
}

#[test]
fn add_a_direct_reference_then_open_a_non_git_folder() {
    let (mut app, rx) = manager();
    let add = at(&mut app, "Add workspace…");
    app.click_dialog(add);
    let confirm = at(&mut app, "Add");
    app.frame(FrameIn::new(vec![egui::Event::Text("/notes".into())]));
    app.click_dialog(confirm);
    let row = at(&mut app, "notes");
    assert_eq!(
        rx.try_recv().unwrap(),
        CatalogRequest::AddFolder("/notes".into())
    );
    app.click_dialog(row);
    let start = Instant::now();
    while app.dialog.is_open() {
        app.frame(FrameIn::idle());
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    assert!(app.take_sent().iter().any(|msg| matches!(msg, ClientMsg::CreateWorkspaceIn { directory, .. } if directory.as_str() == "/notes")));
}

#[test]
fn adding_a_root_is_distinct_from_adding_or_opening_a_folder() {
    let (mut app, rx) = manager();
    let add = at(&mut app, "Add scan root…");
    app.click_dialog(add);
    let scan = at(&mut app, "Add and scan");
    app.frame(FrameIn::new(vec![egui::Event::Text("/notes".into())]));
    app.click_dialog(scan);
    at(&mut app, "Rescan all");
    assert_eq!(
        rx.try_recv().unwrap(),
        CatalogRequest::AddRoot("/notes".into())
    );
    assert!(rx.is_empty());
    assert!(
        !app.take_sent()
            .iter()
            .any(|msg| matches!(msg, ClientMsg::CreateWorkspaceIn { .. }))
    );
}

#[test]
fn the_manager_attaches_a_detached_workspace_in_an_overview_only_window() {
    let mut app = ClientApp::for_test();
    app.settle();
    app.empty = crate::app::empty_window::EmptyWindow::new(&AttachTo::Overview);
    app.set_workspaces(vec![WorkspaceSummary {
        id: 7.into(),
        name: WireName::cut("Detached"),
        ..Default::default()
    }]);
    app.run(Command::WorkspaceManager);
    let row = at(&mut app, "Detached");
    app.click_dialog(row);
    assert!(app.empty.attaching());
    assert!(app.take_sent().contains(&ClientMsg::SwitchWorkspace {
        to: AttachTo::Workspace(7.into()),
        launch: None
    }));
}

#[test]
fn filtering_by_path_keeps_the_filter_in_place() {
    let (mut app, _rx) = manager();
    let add = at(&mut app, "Add workspace…");
    let filter = at(&mut app, "Filter by name or path");
    app.click_dialog(filter);
    app.frame(FrameIn::new(vec![egui::Event::Text("/SRC".into())]));
    let project = at(&mut app, "project");
    assert!(project.y > filter.y);
    assert_eq!(at(&mut app, "Add workspace…"), add);
    app.frame(FrameIn::new(vec![egui::Event::Text("/missing".into())]));
    at(&mut app, "No matching workspaces.");
    assert_eq!(at(&mut app, "Add workspace…"), add);
}
