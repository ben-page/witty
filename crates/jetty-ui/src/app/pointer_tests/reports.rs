//! Pointer tests: mouse reports and the row-and-column test.

use egui::{PointerButton, pos2};
use jetty_protocol::{ClientMsg, MouseKind, MouseMode};

use super::{lane, reports, stacked_with_panel};
use crate::app::ClientApp;
use crate::app::test_support::{FrameIn, tabs, term, term_view};
use crate::cell::Cell;

/// On a grid much wider than it is tall, where a swapped row and column
/// would land on another cell, the cell under the pointer is the one
/// reported to the program and the one select mode's cursor moves onto.
#[test]
fn a_cell_is_row_then_column_everywhere() {
    use crate::key_mode::KeyMode;
    use crate::test_events::press;
    let cell = Cell { row: 4, col: 50 };
    let mut app = ClientApp::for_test();
    app.show(tabs(&[(1, 1)], 0));
    let mut v = term_view(100, 6, 0, 0);
    v.modes.mouse = MouseMode::Click;
    // One cell left of `cell`: select mode starts here and moves right.
    v.program_cursor.row = 4;
    v.program_cursor.col = 49;
    v.program_cursor.visible = true;
    app.add_term(term(1), v);
    app.mirror.focus(term(1));
    // Positions are read from the layout a frame draws.
    app.settle();
    let inner = app.pane_rects(term(1)).0;
    let at = pos2(
        inner.left() + f32::from(cell.col) * 8.0 + 4.0,
        inner.top() + f32::from(cell.row) * 16.0 + 8.0,
    );
    assert_eq!(app.cell(term(1), at), Some(cell));
    app.press_at(at);
    app.release_at(at);
    assert_eq!(
        reports(&app.take_sent()),
        [
            (term(1), MouseKind::Press, 0, cell),
            (term(1), MouseKind::Release, 0, cell),
        ]
    );
    app.enter_select_mode(term(1));
    app.frame(vec![press(egui::Key::ArrowRight)]);
    let KeyMode::Select(mode) = &app.mode else {
        panic!("select mode is on");
    };
    assert_eq!(Some(mode.cursor), app.pos_of(term(1), cell));
    let drawn = app.mirror.term(term(1)).expect("a screen").grid.cursor;
    assert_eq!(
        Cell {
            row: drawn.row,
            col: drawn.col
        },
        cell
    );
}

#[test]
fn mouse_reports_carry_no_platform_bits() {
    // The key tap says Super and Num Lock are held; a mouse report keeps egui's three bits (ADR-0033). (Shift would
    // take the press for a selection.)
    let tap = crate::key_tags::FakeTap::default();
    let mut app = stacked_with_panel();
    app.set_key_tap(Box::new(tap.clone()));
    let mut v = term_view(80, 24, 0, 0);
    v.modes.mouse = MouseMode::Click;
    app.add_term(term(1), v);
    tap.set_mods(Some(
        jetty_platform::KeyMods::SUPER.union(jetty_platform::KeyMods::NUM_LOCK),
    ));
    app.frame(Vec::new());
    app.take_sent();
    let at = lane(&app, term(1)).center();
    app.frame(FrameIn::new(vec![egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::ALT,
    }]));
    let mods: Vec<u8> = app
        .take_sent()
        .iter()
        .filter_map(|m| match m {
            ClientMsg::Mouse { term: t, event } if *t == term(1) => Some(event.mods),
            _ => None,
        })
        .collect();
    assert_eq!(mods, [2], "Alt alone");
}
