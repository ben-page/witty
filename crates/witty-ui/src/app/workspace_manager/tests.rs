use egui::{PointerButton, Pos2};
use std::sync::Arc;
use std::time::{Duration, Instant};
use witty_core::{CatalogRequest, WorkspaceCatalog};
use witty_preview::{FileFacts, FileKind};
use witty_protocol::{AttachTo, ClientMsg, WireName, WirePath, WorkspaceSummary};

use crate::app::tab_bar_tests::with_tabs;
use crate::app::test_support::{AREA, FakeFiles, FrameIn, shapes, text};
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
    app.profiles.home = Some("/src".into());
    at(&mut app, "~/project");
    for (label, choice, request) in [
        (
            "~",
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
fn a_discovered_repository_shows_only_its_running_workspace() {
    let (mut app, _rx) = manager();
    at(&mut app, "project");
    app.set_workspaces(vec![WorkspaceSummary {
        id: 5.into(),
        name: WireName::cut("My project"),
        repo: WirePath::new("/src/project/.git"),
        ..Default::default()
    }]);
    let out = app.show_dialog(AREA, 5, vec![]);
    assert!(
        !shapes(&out)
            .iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "project"))
    );
    let path = text(&out, "/src/project").1;
    assert!((path.center().y - text(&out, "My project").1.center().y).abs() < 1.);
    app.click_dialog(path.center());
    assert!(app.take_sent().contains(&ClientMsg::SwitchWorkspace {
        to: AttachTo::Workspace(5.into()),
        launch: None
    }));
}

#[test]
fn a_repository_adopted_during_the_folder_check_is_reused() {
    let (mut app, _rx) = manager();
    at(&mut app, "notes");
    app.frame(FrameIn::new(vec![egui::Event::Text("notes".into())]));
    app.frame(FrameIn::new(crate::test_events::tap(egui::Key::Enter)));
    app.set_workspaces(vec![WorkspaceSummary {
        id: 5.into(),
        name: WireName::cut("Notes team"),
        repo: WirePath::new("/notes/.git"),
        ..Default::default()
    }]);
    let start = Instant::now();
    while app.dialog.is_open() {
        app.frame(FrameIn::idle());
        assert!(start.elapsed() < Duration::from_secs(2));
    }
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

#[test]
fn manager_and_folder_forms_share_a_roomy_size_that_fits_a_small_window() {
    use crate::app::test_support::{dialog_rect, window};
    let (mut app, _rx) = manager();
    for label in ["Add workspace…", "Add scan root…"] {
        let open = at(&mut app, label);
        let size = dialog_rect(&app).size();
        assert_eq!(
            size,
            crate::overview::frame::layout(AREA, app.mirror.area(), true)
                .sheet
                .size()
        );
        app.click_dialog(open);
        let back = at(&mut app, "Back");
        assert_eq!(dialog_rect(&app).size(), size);
        app.click_dialog(back);
    }
    let small = window(480., 400.);
    let out = app.show_dialog(small, 6, vec![]);
    assert!(small.contains_rect(dialog_rect(&app)));
    assert!(small.contains_rect(text(&out, "Close").1));
    assert!(small.contains_rect(text(&out, "Rescan all").1));
}

#[test]
fn type_to_filter_then_enter_opens_the_match() {
    let (mut app, _rx) = manager();
    at(&mut app, "notes");
    app.frame(FrameIn::new(vec![egui::Event::Text("NOTES".into())]));
    app.frame(FrameIn::new(crate::test_events::tap(egui::Key::Enter)));
    let start = Instant::now();
    while app.dialog.is_open() {
        app.frame(FrameIn::idle());
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    assert!(app.take_sent().iter().any(|msg| matches!(msg, ClientMsg::CreateWorkspaceIn { directory, .. } if directory.as_str() == "/notes")));
}

#[test]
fn paths_align_and_the_list_uses_the_window_height() {
    let (mut app, _rx) = manager();
    at(&mut app, "notes");
    app.set_workspaces(
        (1..=9)
            .map(|id| WorkspaceSummary {
                id: id.into(),
                name: WireName::cut(format!("A{id}")),
                directory: WirePath::new(format!("/projects/app-{id}")),
                ..Default::default()
            })
            .collect(),
    );
    let out = app.show_dialog(AREA, 5, vec![]);
    let path = text(&out, "/projects/app-1").1;
    let notes = text(&out, "/notes").1;
    assert!((path.left() - notes.left()).abs() < 1.);
    assert!(notes.bottom() < text(&out, "Scan roots").1.top());
    text(&out, "Running");
    text(&out, "Saved");
}

#[test]
fn down_then_enter_opens_the_next_matching_workspace() {
    let (mut app, _rx) = manager();
    app.set_workspaces(vec![WorkspaceSummary {
        id: 7.into(),
        name: WireName::cut("Notes team"),
        ..Default::default()
    }]);
    at(&mut app, "notes");
    app.frame(FrameIn::new(vec![egui::Event::Text("notes".into())]));
    for key in [egui::Key::ArrowDown, egui::Key::Enter] {
        app.frame(FrameIn::new(crate::test_events::tap(key)));
    }
    assert!(app.take_sent().contains(&ClientMsg::SwitchWorkspace {
        to: AttachTo::Workspace(7.into()),
        launch: None
    }));
}

#[test]
fn picker_browses_one_level_at_a_time_and_saves_only_on_confirmation() {
    let (mut app, rx) = manager();
    let home = tempfile::tempdir().unwrap();
    let folder = home.path().join("Examples");
    std::fs::create_dir_all(folder.join("Nested")).unwrap();
    app.files = Arc::new(witty_preview::LocalFiles);
    app.profiles.home = Some(home.path().display().to_string());
    let add = at(&mut app, "Add workspace…");
    app.click_dialog(add);
    at(&mut app, "~");
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::WorkspaceManager(m)) if m.picker.empty()));
    app.frame(FrameIn::new(vec![egui::Event::Text("~/".into())]));
    let examples = at(&mut app, "Examples");
    app.click_dialog(examples);
    at(&mut app, "~/Examples");
    let nested = at(&mut app, "Nested");
    app.click_dialog(nested);
    at(&mut app, "No subfolders here.");
    let up = at(&mut app, "↑ Up");
    app.click_dialog(up);
    let confirm = at(&mut app, "Add");
    assert!(rx.is_empty());
    app.click_dialog(confirm);
    at(&mut app, "Scan roots");
    assert_eq!(
        rx.try_recv().unwrap(),
        CatalogRequest::AddFolder(folder.display().to_string())
    );
}

#[test]
fn menu_buttons_expose_actions_without_right_clicking() {
    let (mut app, rx) = manager();
    let notes = at(&mut app, "notes");
    let more = at(&mut app, "…");
    app.click_dialog(egui::pos2(more.x, notes.y));
    let hide = at(&mut app, "Remove from manager");
    app.click_dialog(hide);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        CatalogRequest::HideFolder("/notes".into())
    );
    let root = at(&mut app, "/src");
    app.click_dialog(root);
    let scan = at(&mut app, "Rescan directory");
    app.click_dialog(scan);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        CatalogRequest::Rescan(Some("/src".into()))
    );
}
