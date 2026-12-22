//! Pointer tests: clicks, words and block selection.

use egui::pos2;
use witty_protocol::ClientMsg;

use super::{cell_point, double_click_held, selected_offsets, stacked_with_panel, word_span};
use crate::app::ClientApp;
use crate::app::test_support::{FrameIn, term};

#[test]
fn a_triple_click_on_a_partly_evicted_line_starts_at_oldest() {
    use witty_protocol::{Pos, PosRange, ScreenView};
    let mut app = stacked_with_panel();
    let oldest = Pos::new(ScreenView::Primary, 0, 40);
    let v = app.mirror.term_mut(term(1)).unwrap();
    v.row_starts[0] = oldest;
    v.oldest = oldest;
    // The first row, the partly evicted one.
    let p = app.pane_rects(term(1)).0.min + egui::vec2(2.0, 2.0);
    app.take_sent();
    for pressed in [true, false, true, false, true, false] {
        // Inside the multi-click window.
        app.frame(
            FrameIn::new(vec![egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }])
            .after(0.1),
        );
    }
    let kind = app.selection.current().map(|s| s.kind);
    assert_eq!(kind, Some(crate::selection::SelKind::Line));
    let ranges: Vec<PosRange> = app
        .take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::SelectRange { range, .. } => Some(range),
            _ => None,
        })
        .collect();
    assert_eq!(ranges.len(), 1);
    assert!(ranges[0].start >= oldest, "{:?}", ranges[0]);
}

#[test]
fn a_drag_left_from_a_double_clicked_word_keeps_the_word() {
    let mut app = stacked_with_panel();
    // The word is columns 4 to 10; the double-click is on column 6.
    let request = double_click_held(&mut app, 6);
    app.deliver(word_span(request, 4, 10));
    assert_eq!(selected_offsets(&app), (4, 10), "the word");
    app.move_to(cell_point(&app, 1, 0));
    assert_eq!(
        selected_offsets(&app),
        (1, 10),
        "left: head to the word's end"
    );
    // Back across the word: the word's start to the head.
    app.move_to(cell_point(&app, 14, 0));
    assert_eq!(
        selected_offsets(&app),
        (4, 14),
        "right: word's start to head"
    );
    // Back inside the word: the word alone.
    app.move_to(cell_point(&app, 8, 0));
    assert_eq!(selected_offsets(&app), (4, 10), "inside: the word");
    app.move_to(cell_point(&app, 2, 0));
    assert_eq!(selected_offsets(&app), (2, 10), "left again");
}

#[test]
fn a_drag_before_the_word_span_arrives_keeps_the_word() {
    use witty_protocol::{Pos, PosRange, ScreenView};
    let mut app = stacked_with_panel();
    let request = double_click_held(&mut app, 6);
    app.move_to(cell_point(&app, 1, 0));
    app.deliver(word_span(request, 4, 10));
    assert_eq!(selected_offsets(&app), (1, 10), "the drag's head kept");
    app.release_at(cell_point(&app, 1, 0));
    let ranges: Vec<PosRange> = app
        .take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::SelectRange { range, .. } => Some(range),
            _ => None,
        })
        .collect();
    let row0 = |offset| Pos::new(ScreenView::Primary, 0, offset);
    assert_eq!(
        ranges,
        vec![PosRange::new(row0(1), row0(10))],
        "offered once"
    );
}

#[test]
fn two_presses_on_one_spot_are_two_single_clicks() {
    let mut app = stacked_with_panel();
    let p = app.pane_rects(term(1)).0.center();
    for _ in 0..2 {
        app.press_at(p);
        let kind = app.selection.current().map(|s| s.kind);
        assert_eq!(kind, Some(crate::selection::SelKind::Cell));
        app.release_at(p);
    }
}

#[test]
fn ctrl_alt_drag_selects_a_block_and_copies_it_as_one() {
    use crate::selection::SelKind;
    use witty_protocol::{Pos, PosRange, ScreenView};
    let mut app = stacked_with_panel();
    let inner = app.pane_rects(term(1)).0;
    // The cell (col, row) of terminal 1 at `CELL_PX` (8 × 16 points).
    let at = |col: f32, row: f32| {
        pos2(
            inner.left() + col * 8.0 + 4.0,
            inner.top() + row * 16.0 + 8.0,
        )
    };
    app.press_with(at(10.0, 1.0), egui::Modifiers::CTRL | egui::Modifiers::ALT);
    assert_eq!(
        app.selection.current().map(|s| s.kind),
        Some(SelKind::Block)
    );
    app.move_to(at(3.0, 4.0));
    app.take_sent();
    app.release_at(at(3.0, 4.0));
    let p = |line, offset| Pos::new(ScreenView::Primary, line, offset);
    assert_eq!(
        app.take_sent(),
        [ClientMsg::SelectRange {
            term: term(1),
            range: PosRange::new(p(1, 10), p(4, 3)),
            block: true,
        }]
    );
    // The highlight is the rectangle: columns 3 to 10 on rows 1 to 4.
    let sel = app.selection.current().cloned().expect("a selection");
    let v = &app.mirror.term(term(1)).expect("a screen");
    let cells = crate::term_view::sel_range(&sel, &v.row_starts, v.grid.cols()).expect("visible");
    assert!(cells.block);
    assert_eq!(cells.cols_on_row(2, v.grid.cols()), Some((3, 11)));
}

#[test]
fn copy_explains_shift_drag_only_when_the_keyboard_terminal_reports_the_mouse() {
    use crate::test_events::{press_with, release};
    use egui::{Key, Modifiers};
    use witty_protocol::MouseMode;

    let mut app = stacked_with_panel();
    app.mirror.term_mut(term(1)).unwrap().modes.mouse = MouseMode::Drag;
    let copy = |app: &mut ClientApp| {
        let mods = Modifiers::CTRL | Modifiers::SHIFT;
        app.take_sent();
        app.frame(vec![press_with(Key::C, mods), release(Key::C, mods)]);
        app.take_sent()
    };

    app.mirror.focus(term(2));
    copy(&mut app);
    assert!(
        app.notice.is_none(),
        "only the other pane reports the mouse"
    );

    let from = cell_point(&app, 2, 1);
    let to = cell_point(&app, 9, 1);
    app.press_at(from);
    app.move_to(to);
    app.release_at(to);
    assert!(copy(&mut app).is_empty());
    assert_eq!(
        app.notice.take().map(|(text, _)| text).as_deref(),
        Some("Hold Shift while dragging to select terminal text.")
    );

    app.press_with(from, Modifiers::SHIFT);
    app.move_to(to);
    app.release_at(to);
    assert!(matches!(
        copy(&mut app).as_slice(),
        [ClientMsg::SelectRange { term: id, .. }] if *id == term(1)
    ));
    assert!(app.notice.is_none(), "the selection copied normally");
}

#[test]
fn a_plain_drag_still_copies_a_stream() {
    use witty_protocol::{Pos, PosRange, ScreenView};
    let mut app = stacked_with_panel();
    let inner = app.pane_rects(term(1)).0;
    let at = |col: f32, row: f32| {
        pos2(
            inner.left() + col * 8.0 + 4.0,
            inner.top() + row * 16.0 + 8.0,
        )
    };
    app.press_at(at(10.0, 1.0));
    app.move_to(at(3.0, 4.0));
    app.take_sent();
    app.release_at(at(3.0, 4.0));
    let p = |line, offset| Pos::new(ScreenView::Primary, line, offset);
    assert_eq!(
        app.take_sent(),
        [ClientMsg::SelectRange {
            term: term(1),
            range: PosRange::new(p(1, 10), p(4, 3)),
            block: false,
        }]
    );
}

/// A double click at `p` on terminal 1: two presses within the multi-click
/// window, in one frame.
fn double_click(app: &mut ClientApp, p: egui::Pos2) {
    use crate::test_events::primary;
    app.frame(FrameIn::new(vec![
        primary(p, true),
        primary(p, false),
        primary(p, true),
    ]));
}

#[test]
fn a_double_click_asks_for_the_word_with_the_configured_word_chars() {
    use witty_protocol::{Pos, ScreenView, SpanKind};
    let mut app = stacked_with_panel();
    app.settings.get_mut().selection.word_chars = "_".to_owned();
    let inner = app.pane_rects(term(1)).0;
    double_click(&mut app, pos2(inner.left() + 4.0, inner.top() + 8.0));
    let spans: Vec<_> = app
        .take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::Span {
                at,
                kind,
                word_chars,
                ..
            } => Some((at, kind, word_chars.to_string())),
            _ => None,
        })
        .collect();
    assert_eq!(
        spans,
        [(
            Pos::new(ScreenView::Primary, 0, 0),
            SpanKind::Word,
            "_".to_owned()
        )]
    );
}

#[test]
fn a_drag_inside_a_word_longer_than_the_screen_keeps_it_whole() {
    use witty_protocol::{Pos, ScreenView};
    let mut app = stacked_with_panel();
    let view = app.mirror.term_mut(term(1)).unwrap();
    let cols = u32::from(view.grid.cols());
    for (row, start) in (0_u32..).zip(&mut view.row_starts) {
        *start = Pos::new(ScreenView::Primary, 0, 100_000 + row * cols);
    }
    let bottom = view.grid.rows() - 1;
    let end = 200_000 + u32::from(bottom + 1) * cols - 1;
    let request = double_click_held(&mut app, 6);
    app.deliver(word_span(request, 0, end));
    for row in [0, bottom] {
        app.move_to(cell_point(&app, 1, row));
        assert_eq!(selected_offsets(&app), (0, end));
    }
}
