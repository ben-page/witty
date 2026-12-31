//! The right-click rows for a path and an image, through the real `ClientApp`.
use egui::{Event, FullOutput, Modifiers, OutputCommand, PointerButton, Pos2, Rect};
use std::sync::Arc;
use witty_preview::{FileFacts, FileKind};
use witty_protocol::{LinkTargetView, LinkView, MouseKind, MouseMode, WireText};
use witty_render::SelRange;

use crate::app::ClientApp;
use crate::app::image_click::tests::{at, reports, with_image};
use crate::app::link_worker::LinkWorker;
use crate::app::test_support::{
    AREA, DesktopCall, FakeDesktop, FakeFiles, FrameIn, button_in, shapes, term,
};
use crate::links::DesktopCheck;
use crate::test_events as events;

const PATH: &str = "/tmp/dir/chart.png";

/// [`with_image`], with row 2, columns 2 to 10 a link to `path`.
fn with_path(mouse: MouseMode, path: &str, kind: FileKind, mime: &str) -> (ClientApp, FakeDesktop) {
    let mut app = with_image(mouse, 0);
    let facts = FileFacts {
        kind,
        mime: Some(mime.into()),
    };
    let desktop = FakeDesktop::default();
    desktop
        .file_types
        .lock()
        .unwrap()
        .push((path.into(), mime.into()));
    let files = FakeFiles::with(&[(path, Some(facts.clone()))]);
    app.link_worker = LinkWorker::inline(files, Arc::new(desktop.clone()));
    let pos = at(&app, 3, 2);
    app.move_to(pos);
    app.links.set_hover(
        term(1),
        LinkView::new(
            vec![],
            LinkTargetView::File {
                path: WireText::cut(path),
                line: None,
                col: None,
            },
        ),
        Some(facts),
        None,
        DesktopCheck::Opens,
        vec![SelRange {
            start: (2, 2),
            end: (2, 10),
            block: false,
        }],
    );
    app.take_sent();
    (app, desktop)
}

/// A press and release of the right button in one frame, as a touchpad tap sends them.
fn right_tap(app: &mut ClientApp, pos: Pos2) -> FullOutput {
    let tap = [true, false]
        .map(|down| events::button(pos, PointerButton::Secondary, down, Modifiers::NONE));
    let mut all = vec![Event::PointerMoved(pos)];
    all.extend(tap);
    app.frame(FrameIn::new(all).after(0.1));
    app.frame(FrameIn::idle());
    app.frame(FrameIn::idle())
}

/// Clicks the menu row `label`; returns what the click's frames sent to the desktop's clipboard.
fn pick(app: &mut ClientApp, menu: &FullOutput, label: &str) -> Vec<OutputCommand> {
    let pos = button_in(menu, label, AREA).center();
    let mut sent = Vec::new();
    app.frame(FrameIn::new(vec![Event::PointerMoved(pos)]).after(0.1));
    for pressed in [true, false] {
        let out = app.frame(FrameIn::new(vec![events::primary(pos, pressed)]).after(0.1));
        sent.extend(out.platform_output.commands);
    }
    app.flush_worker();
    sent
}

fn has(out: &FullOutput, label: &str) -> bool {
    shapes(out)
        .into_iter()
        .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == label))
}

#[test]
fn a_path_and_an_image_put_their_rows_above_the_pane_menu() {
    for mouse in [MouseMode::Off, MouseMode::Drag] {
        let (mut app, _) = with_path(mouse, PATH, FileKind::Image, "image/png");
        let path = at(&app, 3, 2);
        let out = right_tap(&mut app, path);
        for label in ["Open Preview", "Open Externally", "Copy Path", "Paste"] {
            assert!(has(&out, label), "{mouse:?}: {label}");
        }
        assert!(!has(&out, "Copy Image"));
        let first: Rect = button_in(&out, "Open Preview", AREA);
        assert!(first.bottom() < button_in(&out, "Paste", AREA).top());

        let mut app = with_image(mouse, 0);
        let image = at(&app, 6, 5);
        let out = right_tap(&mut app, image);
        for label in ["Open Preview", "Copy Image", "Paste"] {
            assert!(has(&out, label), "{mouse:?}: {label}");
        }
        assert!(!has(&out, "Copy Path") && !has(&out, "Open Externally"));
        assert_eq!(reports(&app), [], "{mouse:?}");
    }
}

#[test]
fn a_right_click_elsewhere_is_the_programs_or_the_plain_menu() {
    let mut app = with_image(MouseMode::Drag, 0);
    let image = at(&app, 6, 5);
    right_tap(&mut app, image);
    // Closes the menu, and is no longer about the image.
    app.frame(vec![Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    app.frame(FrameIn::idle());
    app.take_sent();
    let beside = at(&app, 40, 15);
    let out = right_tap(&mut app, beside);
    assert!(!has(&out, "Copy Image") && !has(&out, "Paste"));
    assert_eq!(
        reports(&app),
        [(MouseKind::Press, 40, 15), (MouseKind::Release, 40, 15)]
    );

    let mut app = with_image(MouseMode::Off, 0);
    let beside = at(&app, 40, 15);
    let out = right_tap(&mut app, beside);
    assert!(has(&out, "Paste") && !has(&out, "Open Preview"));
}

#[test]
fn copy_path_copies_the_whole_path() {
    let (mut app, _) = with_path(
        MouseMode::Drag,
        "/home/u/a b.md",
        FileKind::Text,
        "text/plain",
    );
    app.profiles.home = Some("/home/u".into());
    let pos = at(&app, 3, 2);
    let menu = right_tap(&mut app, pos);
    assert_eq!(
        pick(&mut app, &menu, "Copy Path"),
        [OutputCommand::CopyText("/home/u/a b.md".into())]
    );
}

#[test]
fn copy_path_refuses_a_name_that_could_run_when_pasted() {
    for path in ["/tmp/a\nrm -rf x", "/tmp/a\u{202e}gnp.sh"] {
        let (mut app, _) = with_path(MouseMode::Off, path, FileKind::Text, "text/plain");
        let pos = at(&app, 3, 2);
        let menu = right_tap(&mut app, pos);
        assert_eq!(pick(&mut app, &menu, "Copy Path"), []);
        let (notice, _) = app.notice.as_ref().expect("a notice");
        assert!(notice.starts_with("Not copied"), "{notice}");
    }
}

#[test]
fn the_rows_preview_and_open_the_file_under_the_press() {
    let (mut app, desktop) = with_path(MouseMode::Drag, PATH, FileKind::Image, "image/png");
    let pos = at(&app, 3, 2);
    let menu = right_tap(&mut app, pos);
    pick(&mut app, &menu, "Open Externally");
    assert!(desktop.calls().contains(&DesktopCall::Path(PATH.into())));
    assert!(!app.text_preview.is_open());
    let (mut app, _) = with_path(MouseMode::Off, PATH, FileKind::Image, "image/png");
    let menu = right_tap(&mut app, pos);
    pick(&mut app, &menu, "Open Preview");
    assert!(app.text_preview.is_open());
}

#[test]
fn a_file_witty_never_opens_still_copies() {
    let tool = "/tmp/tool.bin";
    for (label, want) in [
        ("Open Externally", None),
        ("Copy Path", Some(OutputCommand::CopyText(tool.into()))),
    ] {
        let mime = "application/octet-stream";
        let (mut app, desktop) = with_path(MouseMode::Off, tool, FileKind::Other, mime);
        let pos = at(&app, 3, 2);
        let menu = right_tap(&mut app, pos);
        assert!(!has(&menu, "Open Preview"));
        assert_eq!(pick(&mut app, &menu, label), Vec::from_iter(want));
        let opened = desktop.calls();
        assert!(!opened.iter().any(|c| matches!(c, DesktopCall::Path(_))));
    }
}

#[test]
fn copy_image_copies_every_pixel_sent() {
    let mut app = with_image(MouseMode::Drag, 0);
    let pos = at(&app, 6, 5);
    let menu = right_tap(&mut app, pos);
    let mut sent = pick(&mut app, &menu, "Copy Image");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while sent.is_empty() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(2));
        sent = app.frame(FrameIn::idle()).platform_output.commands;
    }
    let [OutputCommand::CopyImage(image)] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(image.resolution(), [2, 1]);
    assert_eq!(
        image.pixels(),
        [
            egui::Color32::from_rgb(255, 0, 0),
            egui::Color32::from_rgb(0, 255, 0)
        ]
    );
}
