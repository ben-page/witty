//! A selection drag held past terminal 1's top or bottom edge keeps
//! scrolling terminal 1 (#584): up into history, down toward live, faster the
//! farther it is, while the pointer is still or gone from the window. The
//! head follows the rows the server's view brings; once the drag is back
//! inside, released, lost, covered or ended by Select All, nothing scrolls or
//! repaints, and it moves no other terminal's selection.

use std::time::Duration;

use egui::{Event, Modifiers, Pos2, pos2};
use witty_protocol::{ClientMsg, MouseMode, Pos, ScreenView, TerminalId};

use super::super::test_support::{AREA, FrameIn, term, term_view};
use super::super::{ClientApp, Dialog};
use super::{ROWS, cell_point, stacked_with_panel};
use crate::selection::{SelKind, Selection};

/// Seconds between the held frames: 1 row a frame at 8 points past.
const HELD_DT: f64 = 0.125;

/// Terminal 1 shows `offset` lines back of its `history`: its row `r` starts
/// line `100 - offset + r`, as the server's view of it would.
fn show_at(app: &mut ClientApp, offset: u32) {
    let v = app.mirror.term_mut(term(1)).expect("terminal 1's screen");
    v.viewport_offset = offset;
    v.row_starts = (0..u32::from(ROWS))
        .map(|r| Pos::new(ScreenView::Primary, u64::from(100 - offset + r), 0))
        .collect();
}

/// [`stacked_with_panel`], terminal 1 with `history` lines and `offset`
/// lines back.
fn app_at(history: u32, offset: u32) -> ClientApp {
    let mut app = stacked_with_panel();
    *app.mirror.term_mut(term(1)).expect("terminal 1's screen") =
        term_view(80, ROWS, history, offset);
    show_at(&mut app, offset);
    app
}

/// Where terminal 1's grid is drawn: the edges a drag is held past.
fn grid1(app: &ClientApp) -> egui::Rect {
    app.drawn_grid(term(1))
}

/// The point `dy` points above terminal 1's grid (below it, for a negative
/// `dy`), over the pressed cell's column.
fn above(app: &ClientApp, dy: f32) -> Pos2 {
    pos2(cell_point(app, 5, 3).x, grid1(app).top() - dy)
}

/// The point `dy` points below terminal 1's grid.
fn below(app: &ClientApp, dy: f32) -> Pos2 {
    pos2(cell_point(app, 5, 3).x, grid1(app).bottom() + dy)
}

/// Presses terminal 1's cell (5, 3) and moves the pointer to `p`, dropping
/// what was sent before the move.
fn drag_to(app: &mut ClientApp, p: Pos2) {
    app.press_at(cell_point(app, 5, 3));
    app.take_sent();
    app.frame(FrameIn::new(vec![Event::PointerMoved(p)]));
}

/// One held frame, [`HELD_DT`] after the last: its repaint delay.
fn held(app: &mut ClientApp) -> Duration {
    app.frame(FrameIn::idle().after(HELD_DT)).viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

/// The `Scroll`s sent since the last look, in order.
fn scrolls(app: &ClientApp) -> Vec<(TerminalId, i32)> {
    app.take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::Scroll { term, delta } => Some((term, delta)),
            _ => None,
        })
        .collect()
}

/// The rows terminal 1 scrolled over a drag to `p` and 4 held frames.
fn rows_in_4_frames(mut app: ClientApp, p: Pos2) -> i32 {
    drag_to(&mut app, p);
    for _ in 0..4 {
        held(&mut app);
    }
    let sent = scrolls(&app);
    assert!(sent.iter().all(|(t, _)| *t == term(1)), "{sent:?}");
    sent.iter().map(|(_, d)| d).sum()
}

/// Nothing scrolled since the caller last drained the sends (its ending
/// frame included) or in eight held frames, and the last asks for no repaint.
/// Eight, not three: a release over the tab bar leaves egui's own tooltip and
/// area fades repainting for five frames.
fn assert_stopped(app: &mut ClientApp, what: &str) {
    let mut delay = Duration::ZERO;
    for _ in 0..8 {
        delay = held(app);
    }
    assert_eq!(scrolls(app), [], "{what}");
    assert_eq!(delay, Duration::MAX, "{what}");
}

#[test]
fn a_drag_held_above_the_top_keeps_scrolling_back() {
    let mut app = app_at(100, 0);
    let p = above(&app, 8.0);
    drag_to(&mut app, p);
    for i in 0..4 {
        let delay = held(&mut app);
        assert!(delay <= Duration::from_millis(125), "frame {i}: {delay:?}");
    }
    let sent = scrolls(&app);
    assert!(
        sent.iter().all(|(t, d)| *t == term(1) && *d > 0),
        "{sent:?}"
    );
    let sum: i32 = sent.iter().map(|(_, d)| d).sum();
    assert!((4..=5).contains(&sum), "{sum} rows: {sent:?}");
}

#[test]
fn the_head_follows_the_rows_the_server_scrolls_in() {
    let head = |app: &ClientApp| app.selection.current().expect("a selection").head;
    let line = |l: u64| Pos::new(ScreenView::Primary, l, 5);
    let mut app = app_at(100, 0);
    let p = above(&app, 8.0);
    drag_to(&mut app, p);
    let mut sent = 0;
    // Each step: the view the server has answered with (lines back), then
    // the head on that view's first row, whatever count of rows has gone out.
    for (back, want) in [(0, 100), (0, 100), (1, 99), (3, 97)] {
        show_at(&mut app, back);
        held(&mut app);
        sent += scrolls(&app).iter().map(|(_, d)| d).sum::<i32>();
        assert_eq!(head(&app), line(want), "{back} back, {sent} rows sent");
    }
    // Rows went out ahead of every answer: a head predicted from them would
    // not be on the view's first row.
    assert!(sent > 3, "{sent} rows sent");
    let sel = app.selection.current().expect("a selection");
    assert_eq!(sel.anchor, line(103));
    app.release_at(p);
    let ranges: Vec<_> = app
        .take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::SelectRange { range, .. } => Some(range),
            _ => None,
        })
        .collect();
    assert_eq!(ranges.len(), 1, "{ranges:?}");
    assert_eq!(ranges[0].start.line, 97, "{ranges:?}");
}

#[test]
fn at_the_live_screen_a_drag_below_scrolls_nothing() {
    let mut app = app_at(100, 0);
    let p = below(&app, 20.0);
    drag_to(&mut app, p);
    assert_stopped(&mut app, "at the live screen");
}

#[test]
fn scrolled_back_a_drag_below_scrolls_toward_live() {
    let mut app = app_at(100, 10);
    let p = below(&app, 20.0);
    drag_to(&mut app, p);
    for _ in 0..4 {
        held(&mut app);
    }
    let sent = scrolls(&app);
    assert!(!sent.is_empty(), "{sent:?}");
    assert!(
        sent.iter().all(|(t, d)| *t == term(1) && *d < 0),
        "{sent:?}"
    );
}

#[test]
fn with_no_scrollback_nothing_scrolls() {
    for (p, what) in [(8.0, "above"), (-20.0, "below")] {
        let mut app = app_at(0, 0);
        let at = if p > 0.0 {
            above(&app, p)
        } else {
            below(&app, -p)
        };
        drag_to(&mut app, at);
        assert_stopped(&mut app, what);
    }
}

#[test]
fn back_inside_or_released_or_lost_it_stops() {
    type End = fn(&mut ClientApp, Pos2);
    let runs: [(&str, End); 3] = [
        ("back inside", |app, _| {
            let inside = cell_point(app, 5, 5);
            app.frame(FrameIn::new(vec![Event::PointerMoved(inside)]).after(HELD_DT));
        }),
        ("released", |app, p| app.release_at(p)),
        ("lost", |app, p| app.lose_release(p)),
    ];
    for (what, end) in runs {
        let mut app = app_at(100, 0);
        let p = above(&app, 8.0);
        drag_to(&mut app, p);
        held(&mut app);
        assert!(!scrolls(&app).is_empty(), "{what}: scrolling first");
        end(&mut app, p);
        assert_stopped(&mut app, what);
    }
}

#[test]
fn the_pointer_leaving_the_window_keeps_it_scrolling() {
    let mut app = app_at(100, 0);
    let p = above(&app, 8.0);
    drag_to(&mut app, p);
    app.frame(FrameIn::new(vec![Event::PointerGone]).after(HELD_DT));
    app.take_sent();
    for i in 0..3 {
        let delay = held(&mut app);
        assert!(delay <= Duration::from_millis(125), "frame {i}: {delay:?}");
        assert_eq!(scrolls(&app), [(term(1), 1)], "frame {i}");
    }
}

#[test]
fn a_dialog_opening_mid_drag_ends_it() {
    let mut app = app_at(100, 0);
    let p = above(&app, 8.0);
    drag_to(&mut app, p);
    assert!(!scrolls(&app).is_empty(), "scrolling first");
    assert!(app.open_dialog(Dialog::About));
    app.show_dialog(AREA, 1, Vec::new());
    assert_stopped(&mut app, "covered");
    assert_eq!(app.pointer.selection_drag(), None);
}

#[test]
fn select_all_mid_drag_ends_it() {
    for t in [term(1), term(2)] {
        let mut app = app_at(100, 0);
        let p = above(&app, 8.0);
        drag_to(&mut app, p);
        held(&mut app);
        assert!(!scrolls(&app).is_empty(), "{t:?}: scrolling first");
        app.select_all(t);
        let all = app.selection.current().cloned();
        assert_eq!(all.as_ref().map(|s| s.term), Some(t));
        for _ in 0..4 {
            held(&mut app);
        }
        assert_eq!(app.selection.current(), all.as_ref(), "{t:?}");
        assert_stopped(&mut app, "after Select All");
        assert_eq!(app.pointer.selection_drag(), None);
    }
}

#[test]
fn the_drag_moves_no_other_terminal_s_selection() {
    let mut app = app_at(100, 0);
    let p = above(&app, 8.0);
    drag_to(&mut app, p);
    let other = Selection {
        term: term(2),
        anchor: Pos::new(ScreenView::Primary, 0, 0),
        head: Pos::new(ScreenView::Primary, 1, 3),
        kind: SelKind::Cell,
        word: None,
    };
    app.selection.set(Some(other.clone()));
    for _ in 0..4 {
        held(&mut app);
    }
    assert_eq!(app.selection.current(), Some(&other));
}

#[test]
fn farther_is_faster() {
    let app = app_at(100, 0);
    let (near, far) = (above(&app, 8.0), above(&app, 100.0));
    let near = rows_in_4_frames(app_at(100, 0), near);
    let far = rows_in_4_frames(app_at(100, 0), far);
    assert!(far > near, "{far} rows far, {near} near");
}

#[test]
fn a_program_reporting_the_mouse_gets_the_drag() {
    for shift in [false, true] {
        let mut app = app_at(100, 0);
        app.mirror.term_mut(term(1)).expect("a screen").modes.mouse = MouseMode::Drag;
        let p = above(&app, 8.0);
        let mods = if shift {
            Modifiers::SHIFT
        } else {
            Modifiers::NONE
        };
        app.press_with(cell_point(&app, 5, 3), mods);
        app.take_sent();
        app.frame(FrameIn::new(vec![Event::PointerMoved(p)]));
        for _ in 0..4 {
            held(&mut app);
        }
        let sent = scrolls(&app);
        if shift {
            assert!(!sent.is_empty(), "Shift: a selection, which scrolls");
        } else {
            assert_eq!(sent, [], "the program's drag");
        }
    }
}
