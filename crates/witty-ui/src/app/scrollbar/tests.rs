//! The bars' fades and the repaints they ask for, their colours, and the pixel
//! snapping.

use super::super::pointer_tests::{lane, thumb_of};
use super::super::test_support::{FrameIn, shapes, split, term, term_view};
use super::*;
use crate::scrollbar::{FADE_SECS, HOLD_SECS};
use egui::{Color32, Shape, pos2};
use witty_protocol::SplitDir;

/// Terminal 1 beside terminal 2; terminal 1 has 100 lines of scrollback,
/// scrolled back `offset`.
fn side_by_side(offset: u32) -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 100, offset));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    app
}

/// One frame of the scrollbar drawing at `time`, the pointer moved to
/// `hover` first: the repaint it asked for.
fn draw(app: &mut ClientApp, time: f64, hover: Option<Pos2>) -> Duration {
    app.hover(time, hover);
    app.pass(time, |app, ui| {
        app.draw_tab_scrollbars(ui);
        app.draw_scratch_scrollbars(ui);
    })
}

fn scroll_to(app: &mut ClientApp, offset: u32) {
    if let Some(v) = app.mirror.term_mut(term(1)) {
        v.viewport_offset = offset;
    }
}

/// Far from every lane and grid edge.
const AWAY: Pos2 = pos2(100.0, 100.0);

#[test]
fn a_bar_scrolled_back_asks_for_no_repaint() {
    let mut app = side_by_side(5);
    for t in [0.0, 0.5, 5.0] {
        assert_eq!(draw(&mut app, t, Some(AWAY)), Duration::MAX, "at {t}");
    }
}

#[test]
fn a_bar_near_the_edge_asks_for_no_repaint() {
    let mut app = side_by_side(0);
    let (inner, outer) = app.pane_rects(term(1));
    let lane = pane_lane(inner, outer).expect("a lane");
    for (start, p) in [
        (0.0, lane.center()),
        (10.0, pos2(inner.right() - 2.0, inner.center().y)),
    ] {
        assert!(near_edge(inner, lane, outer, p));
        for t in [start, start + 0.5, start + 5.0] {
            assert_eq!(draw(&mut app, t, Some(p)), Duration::MAX, "{p:?} at {t}");
        }
    }
}

#[test]
fn a_dragged_bar_asks_for_no_repaint() {
    let mut app = side_by_side(0);
    app.pointer.start_scroll_drag(ScrollDrag {
        term: term(1),
        grab_dy: 0.0,
        last_sent: 0,
    });
    for t in [0.0, 0.5, 5.0] {
        assert_eq!(draw(&mut app, t, Some(AWAY)), Duration::MAX, "at {t}");
    }
}

#[test]
fn an_offset_change_holds_then_fades_with_repaints() {
    let mut app = side_by_side(5);
    assert_eq!(draw(&mut app, 0.0, Some(AWAY)), Duration::MAX);
    // Back to the bottom: active this frame, not steady.
    scroll_to(&mut app, 0);
    let hold = draw(&mut app, 10.0, Some(AWAY));
    assert!((hold.as_secs_f64() - HOLD_SECS).abs() < 1e-6, "{hold:?}");
    // Fading: a frame at a time until it is gone.
    let fading = draw(&mut app, 10.0 + HOLD_SECS + FADE_SECS / 2.0, Some(AWAY));
    assert!(fading < Duration::from_millis(100), "{fading:?}");
    let gone = draw(&mut app, 10.0 + HOLD_SECS + FADE_SECS + 0.1, Some(AWAY));
    assert_eq!(gone, Duration::MAX);
}

#[test]
fn leaving_the_edge_holds_then_fades() {
    let mut app = side_by_side(0);
    let (inner, outer) = app.pane_rects(term(1));
    let lane = pane_lane(inner, outer).expect("a lane");
    assert_eq!(draw(&mut app, 0.0, Some(lane.center())), Duration::MAX);
    let hold = draw(&mut app, 0.25, Some(AWAY));
    assert!(
        (hold.as_secs_f64() - (HOLD_SECS - 0.25)).abs() < 1e-6,
        "{hold:?}"
    );
}

#[test]
fn a_bar_returning_from_the_alternate_screen_does_not_flash() {
    let mut app = side_by_side(2);
    assert_eq!(draw(&mut app, 0.0, Some(AWAY)), Duration::MAX);
    // On the alternate screen the bar is skipped while its offset changes.
    if let Some(v) = app.mirror.term_mut(term(1)) {
        v.modes.alt_screen = true;
        v.viewport_offset = 0;
    }
    assert_eq!(draw(&mut app, 10.0, Some(AWAY)), Duration::MAX);
    // Back on the primary screen at the offset it already has: not active.
    if let Some(v) = app.mirror.term_mut(term(1)) {
        v.modes.alt_screen = false;
    }
    assert_eq!(draw(&mut app, 20.0, Some(AWAY)), Duration::MAX);
}

#[test]
fn hovering_the_right_padding_shows_the_bar() {
    let mut app = side_by_side(0);
    let (inner, outer) = app.pane_rects(term(1));
    let lane = pane_lane(inner, outer).expect("a lane");
    // Between the lane's right edge and the pane's outer edge.
    let pad = pos2(f32::midpoint(lane.right(), outer.right()), inner.center().y);
    assert!(outer.contains(pad) && !lane.contains(pad), "{pad:?}");
    assert_eq!(draw(&mut app, 0.0, Some(pad)), Duration::MAX);
    // Leaving it starts the hold: the bar was showing.
    let hold = draw(&mut app, 0.25, Some(AWAY));
    assert!(
        (hold.as_secs_f64() - (HOLD_SECS - 0.25)).abs() < 1e-6,
        "{hold:?}"
    );
}

/// The fill of every rect drawn exactly at `at` (within a pixel), in order.
fn fills_at(out: &egui::FullOutput, at: Rect) -> Vec<Color32> {
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r)
                if (r.rect.min - at.min).length() < 1.0 && (r.rect.max - at.max).length() < 1.0 =>
            {
                Some(r.fill)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_bar_takes_the_chromes_scroll_colours() {
    let mut app = side_by_side(0);
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    app.settle();
    let (lane, thumb) = (lane(&app, term(1)), thumb_of(&app, term(1)));
    let hover = |p| FrameIn::new(vec![egui::Event::PointerMoved(p)]);
    let out = app.frame(hover(lane.center()));
    let c = app.chrome;
    assert_eq!(
        fills_at(&out, lane),
        [c.scroll_track.gamma_multiply(TRACK_ALPHA)],
        "the track"
    );
    assert_eq!(fills_at(&out, thumb), [c.scroll_thumb], "the thumb");
    // Near the edge but off the lane: the thumb alone.
    let out = app.frame(hover(lane.left_center() - egui::vec2(4.0, 0.0)));
    assert_eq!(fills_at(&out, lane), [], "no track");
    assert_eq!(fills_at(&out, thumb), [c.scroll_thumb], "the thumb");
}

#[test]
fn lane_thumb_snaps_to_pixels() {
    let r = Rect::from_min_max(pos2(398.3, 10.27), pos2(404.3, 50.9));
    let s = snap_rect(r, 1.1);
    for v in [s.min.x, s.min.y, s.max.x, s.max.y] {
        let px = v * 1.1;
        assert!((px - px.round()).abs() < 1e-3, "{v} is not on a pixel");
    }
    assert!((s.width() - r.width()).abs() <= 1.0 / 1.1 + 1e-4);
    assert_eq!(
        snap_rect(r, 1.0),
        Rect::from_min_max(pos2(398.0, 10.0), pos2(404.0, 51.0))
    );
}
