//! Pointer tests: mouse reports and the row-and-column test.

use egui::{PointerButton, pos2};
use jetty_protocol::{ClientMsg, MouseKind, MouseMode};

use super::{all_report, lane, reports, stacked_with_panel};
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

/// One wheel notch up over `at`: the pointer moves there in a frame of its own, so what the
/// caller reads next is the wheel's.
fn wheel_over(app: &mut ClientApp, at: egui::Pos2) {
    app.frame(vec![egui::Event::PointerMoved(at)]);
    let _ = app.take_sent();
    app.frame(vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, 1.0),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    }]);
}

#[test]
fn a_wheel_in_select_mode_scrolls_instead_of_reaching_the_program() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    app.mirror.term_mut(term(1)).expect("a screen").modes.mouse = MouseMode::Motion;
    app.enter_select_mode(term(1));
    let over_1 = app.pane_rects(term(1)).0.center();
    let over_2 = app.pane_rects(term(2)).0.center();
    let _ = app.take_sent();
    wheel_over(&mut app, over_1);
    let sent = app.take_sent();
    assert!(
        sent.contains(&ClientMsg::Scroll {
            term: term(1),
            delta: 3
        }),
        "scrolls: {sent:?}"
    );
    assert_eq!(reports(&sent), [], "no report");
    // The alternate screen: nothing, with reporting and without.
    for mouse in [MouseMode::Motion, MouseMode::Off] {
        let v = app.mirror.term_mut(term(1)).expect("a screen");
        v.modes.alt_screen = true;
        v.modes.mouse = mouse;
        let _ = app.take_sent();
        wheel_over(&mut app, over_1);
        let sent = app.take_sent();
        assert!(
            !sent
                .iter()
                .any(|m| matches!(m, ClientMsg::Mouse { .. } | ClientMsg::Scroll { .. })),
            "{mouse:?}: {sent:?}"
        );
    }
    // Another terminal's wheel is reported, as today.
    let _ = app.take_sent();
    wheel_over(&mut app, over_2);
    assert!(
        reports(&app.take_sent())
            .iter()
            .any(|(t, ..)| *t == term(2)),
        "terminal 2 gets its wheel"
    );
}

#[test]
fn motion_in_select_mode_never_reaches_the_program() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    app.mirror.term_mut(term(1)).expect("a screen").modes.mouse = MouseMode::Motion;
    app.enter_select_mode(term(1));
    let over_1 = app.pane_rects(term(1)).0.center();
    let over_2 = app.pane_rects(term(2)).0.center();
    let _ = app.take_sent();
    // Hovering across cells of terminal 1: nothing reported.
    for dx in [0.0, 30.0, 60.0] {
        app.move_to(over_1 + egui::vec2(dx, 0.0));
    }
    assert_eq!(reports(&app.take_sent()), [], "no motion report");
    assert!(app.mode.select().is_some(), "select mode stays on");
    // Another terminal's motion is reported, as today.
    app.move_to(over_2);
    assert!(
        reports(&app.take_sent())
            .iter()
            .any(|(t, k, ..)| *t == term(2) && *k == MouseKind::Move),
        "terminal 2 gets its motion"
    );
}

/// A press held for the program when select mode starts in its terminal (a key enters the mode
/// mid-drag): its drag motion stops reaching the program, its release still does.
#[test]
fn a_held_drag_stops_reporting_in_select_mode_but_its_release_is_sent() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    for mouse in [MouseMode::Drag, MouseMode::Motion] {
        app.mirror.term_mut(term(2)).expect("a screen").modes.mouse = mouse;
        let held = super::hold_over_2(&mut app);
        app.enter_select_mode(term(2));
        assert!(app.mode.select().is_some(), "{mouse:?}: select mode on");
        let p = app.pane_rects(term(2)).0.center() + egui::vec2(90.0, 40.0);
        app.move_to(p);
        assert_eq!(reports(&app.take_sent()), [], "{mouse:?}: no drag report");
        app.release_at(p);
        let sent = reports(&app.take_sent());
        assert!(
            matches!(sent.as_slice(), [(t, MouseKind::Release, 0, _)] if *t == term(2)),
            "{mouse:?}: the release alone, got {sent:?} (held at {held:?})"
        );
        app.end_mode();
    }
}
