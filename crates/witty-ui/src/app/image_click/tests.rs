//! Clicks and drags on an image a program drew, through the real `ClientApp`.
use egui::{CursorIcon, Modifiers, PointerButton, Pos2, vec2};
use witty_protocol::{
    ClientMsg, ImageBytes, ImageFormat, ImagePlacement, ImageSnapshot, ImageSource, MouseKind,
    MouseMode, WireVec,
};

use crate::app::ClientApp;
use crate::app::test_support::{CELL_PX, tabs, term, term_view, text};
use crate::app::test_support::{FrameIn, button_in};
use crate::test_events as events;

/// Terminal 1 showing a 2 × 1 pixel image over columns 5 to 14 of rows 4 to 7, at `z`.
pub(in crate::app) fn with_image(mouse: MouseMode, z: i32) -> ClientApp {
    let mut app = ClientApp::for_test();
    crate::chrome::install_fonts(&app.ctx);
    app.show(tabs(&[(1, 1)], 0));
    let mut view = term_view(80, 24, 0, 0);
    view.modes.mouse = mouse;
    let source = ImageSource {
        animation: None,
        id: 1,
        width: 2,
        height: 1,
        compressed: false,
        format: ImageFormat::Rgb,
        data: ImageBytes::try_new([255, 0, 0, 0, 255, 0].as_slice().into()).unwrap(),
    };
    view.images
        .get_or_insert_with(Box::default)
        .replace(&ImageSnapshot {
            sources: WireVec::cut(vec![source]),
            placements: WireVec::cut(vec![ImagePlacement {
                source: 1,
                row: 4,
                col: 5,
                cols: 10,
                rows: 4,
                z,
                ..Default::default()
            }]),
        });
    app.add_term(term(1), view);
    app.settle();
    app.take_sent();
    app
}

/// The centre of terminal 1's cell (`col`, `row`).
pub(in crate::app) fn at(app: &ClientApp, col: u16, row: u16) -> Pos2 {
    app.drawn_grid(term(1)).min
        + vec2(
            (f32::from(col) + 0.5) * CELL_PX.0,
            (f32::from(row) + 0.5) * CELL_PX.1,
        )
}

pub(in crate::app) fn reports(app: &ClientApp) -> Vec<(MouseKind, u16, u16)> {
    app.take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::Mouse { event, .. } => Some((event.kind, event.col, event.row)),
            _ => None,
        })
        .collect()
}

fn click(app: &mut ClientApp, pos: Pos2) {
    app.press_at(pos);
    app.release_at(pos);
}

#[test]
fn a_click_opens_the_image_whether_or_not_the_program_reads_the_mouse() {
    for mouse in [MouseMode::Off, MouseMode::Drag] {
        let mut app = with_image(mouse, 0);
        let pos = at(&app, 6, 5);
        app.press_at(pos);
        assert!(!app.text_preview.is_open(), "{mouse:?}: not on the press");
        app.release_at(pos);
        assert!(app.text_preview.is_open(), "{mouse:?}");
        assert_eq!(reports(&app), [], "{mouse:?}: the click is Witty's");
        app.text_preview.finish_loading();
        app.settle();
        let out = app.frame(FrameIn::idle());
        text(&out, "Terminal image");
        text(&out, "2 × 1");
        button_in(&out, "Copy image", crate::app::test_support::AREA);
    }
}

#[test]
fn a_click_beside_the_image_or_on_one_behind_text_reaches_the_program() {
    for (z, col) in [(0, 15), (-1, 6)] {
        let mut app = with_image(MouseMode::Drag, z);
        let pos = at(&app, col, 5);
        click(&mut app, pos);
        assert!(!app.text_preview.is_open());
        assert_eq!(
            reports(&app),
            [(MouseKind::Press, col, 5), (MouseKind::Release, col, 5)]
        );
    }
}

#[test]
fn a_click_with_a_modifier_reaches_the_program() {
    let mut app = with_image(MouseMode::Drag, 0);
    let pos = at(&app, 6, 5);
    app.press_button_with(pos, PointerButton::Primary, Modifiers::CTRL);
    app.release_with(pos, PointerButton::Primary, Modifiers::CTRL);
    assert!(!app.text_preview.is_open());
    assert_eq!(
        reports(&app),
        [(MouseKind::Press, 6, 5), (MouseKind::Release, 6, 5)]
    );
}

#[test]
fn a_drag_from_an_image_reaches_the_program_from_its_start() {
    let mut app = with_image(MouseMode::Drag, 0);
    let (from, to) = (at(&app, 6, 5), at(&app, 9, 6));
    app.press_at(from);
    app.move_to(to);
    // Back on the first cell: still a drag.
    app.move_to(from);
    app.release_at(from);
    assert!(!app.text_preview.is_open());
    assert_eq!(
        reports(&app),
        [
            (MouseKind::Press, 6, 5),
            (MouseKind::Move, 9, 6),
            (MouseKind::Move, 6, 5),
            (MouseKind::Release, 6, 5)
        ]
    );
}

#[test]
fn a_drag_from_an_image_selects_text() {
    let mut app = with_image(MouseMode::Off, 0);
    let (from, to) = (at(&app, 6, 5), at(&app, 9, 6));
    app.press_at(from);
    app.move_to(to);
    app.release_at(to);
    assert!(!app.text_preview.is_open());
    assert!(app.selection.current().is_some_and(|s| !s.is_empty()));
}

#[test]
fn an_image_gone_under_the_button_gives_the_program_its_click() {
    let mut app = with_image(MouseMode::Drag, 0);
    let pos = at(&app, 6, 5);
    app.press_at(pos);
    app.mirror.term_mut(term(1)).unwrap().images = None;
    app.release_at(pos);
    assert!(!app.text_preview.is_open());
    assert_eq!(
        reports(&app),
        [(MouseKind::Press, 6, 5), (MouseKind::Release, 6, 5)]
    );
}

#[test]
fn a_lost_release_opens_nothing_later() {
    let mut app = with_image(MouseMode::Drag, 0);
    let pos = at(&app, 6, 5);
    app.press_at(pos);
    app.lose_release(pos);
    app.frame(FrameIn::idle());
    app.release_at(pos);
    assert!(!app.text_preview.is_open());
    assert_eq!(reports(&app), []);
}

#[test]
fn a_quick_second_click_selects_no_word_and_keeps_the_open_preview() {
    let mut app = with_image(MouseMode::Off, 0);
    let pos = at(&app, 6, 5);
    let quick_click = |app: &mut ClientApp| {
        for pressed in [true, false] {
            app.frame(FrameIn::new(vec![events::primary(pos, pressed)]).after(0.05));
        }
    };
    quick_click(&mut app);
    app.text_preview.finish_loading();
    app.take_sent();
    quick_click(&mut app);
    assert!(!app.text_preview.is_loading(), "not read again");
    assert!(app.selection.current().is_none());
    let sent = app.take_sent();
    assert!(
        !sent.iter().any(|m| matches!(m, ClientMsg::Span { .. })),
        "{sent:?}"
    );
}

#[test]
fn the_pointer_is_a_hand_only_where_a_click_opens() {
    let mut app = with_image(MouseMode::Motion, 0);
    let mut time = 100.;
    for (col, mods, want) in [
        (6, Modifiers::NONE, CursorIcon::PointingHand),
        (6, Modifiers::SHIFT, CursorIcon::Default),
        (15, Modifiers::NONE, CursorIcon::Default),
    ] {
        time += 1.;
        let pos = at(&app, col, 5);
        assert_eq!(app.hover_with(time, pos, mods), want, "{col} {mods:?}");
    }
}
