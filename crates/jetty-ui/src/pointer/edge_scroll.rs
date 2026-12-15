//! The edge auto-scroll rule: a drag held past a view's top or bottom edge.
//!
//! From how far the pointer is past the edge, whether the view can scroll that
//! way and egui's clock, [`EdgeScroll::tick`] gives the whole rows to scroll
//! this frame and when to repaint next. It is pure: time is an argument.

#![cfg_attr(
    not(test),
    expect(dead_code, reason = "used by the selection drags (Tasks 3, 4)")
)]

use std::time::Duration;

/// Rows a second at the edge itself.
pub(crate) const EDGE_MIN_RATE: f32 = 4.0;
/// Rows a second added per point past the edge.
pub(crate) const EDGE_RATE_PER_POINT: f32 = 0.5;
/// The most rows a second, however far past.
pub(crate) const EDGE_MAX_RATE: f32 = 60.0;
/// The most seconds one frame counts, so a stalled frame cannot jump far.
/// It is `1 / EDGE_MIN_RATE`, the longest repaint the rule ever asks for, so
/// a frame that waited for its own repaint is never clamped: only a stalled
/// one is.
pub(crate) const EDGE_MAX_DT: f64 = 0.25;
/// The soonest repaint asked for, in seconds.
const MIN_REPAINT_SECS: f32 = 0.004;

/// How far `y` is past the `top` and `bottom` edges: negative above, positive
/// below, 0 inside. On an edge, or NaN, counts as inside.
pub(crate) fn past_edge(y: f32, top: f32, bottom: f32) -> f32 {
    if y < top {
        y - top
    } else if y > bottom {
        y - bottom
    } else {
        0.0
    }
}

/// Rows a second for a pointer `past` points beyond an edge.
pub(crate) fn edge_rate(past: f32) -> f32 {
    (EDGE_MIN_RATE + EDGE_RATE_PER_POINT * past.abs()).min(EDGE_MAX_RATE)
}

/// Whether the view can scroll each way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Room {
    /// Toward earlier text.
    pub(crate) up: bool,
    /// Toward later text.
    pub(crate) down: bool,
}

/// One frame's answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[must_use]
pub(crate) struct EdgeStep {
    /// Rows to scroll: negative is up (earlier text).
    pub(crate) rows: i32,
    /// When to repaint for the next row, or `None` when nothing is due.
    pub(crate) repaint: Option<Duration>,
}

/// The auto-scroll of one drag.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct EdgeScroll {
    /// The part of a row owed, under 1.
    carry: f32,
    /// The clock at the last tick past an edge.
    last: Option<f64>,
    /// Which edge the last tick was past.
    up: bool,
}

impl EdgeScroll {
    /// One frame of a drag whose pointer is `past` points beyond an edge
    /// (see [`past_edge`]), at clock `now` in seconds. Inside, or with no
    /// `room` that way, it resets and asks for nothing. On entry, or when the
    /// side changes, one row goes at once.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a frame counts at most EDGE_MAX_DT (0.25 s) at 60 rows a second: 15 rows"
    )]
    pub(crate) fn tick(&mut self, past: f32, room: Room, now: f64) -> EdgeStep {
        let up = past < 0.0;
        let room_that_way = if up {
            room.up
        } else if past > 0.0 {
            room.down
        } else {
            false
        };
        if !room_that_way {
            *self = Self::default();
            return EdgeStep::default();
        }
        let rate = edge_rate(past);
        let rows = match self.last {
            Some(last) if self.up == up => {
                // `now > last` is false for NaN, so no input can add time.
                let dt = if now > last {
                    (now - last).min(EDGE_MAX_DT)
                } else {
                    0.0
                };
                self.carry += rate * dt as f32;
                let whole = self.carry.floor();
                self.carry -= whole;
                whole as i32
            }
            _ => {
                self.carry = 0.0;
                self.last = Some(now);
                1
            }
        };
        // `last` only moves forward, so a clock that went back adds no time
        // when it returns.
        if self
            .last
            .is_none_or(|l| l.is_nan() || (now.is_finite() && now > l))
        {
            self.last = Some(now);
        }
        self.up = up;
        let secs = ((1.0 - self.carry) / rate).max(MIN_REPAINT_SECS);
        EdgeStep {
            rows: if up { -rows } else { rows },
            repaint: Some(Duration::from_secs_f32(secs)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: Room = Room {
        up: true,
        down: true,
    };

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn inside_the_view_nothing_scrolls_or_repaints() {
        let mut e = EdgeScroll::default();
        assert_eq!(e.tick(0.0, BOTH, 0.0), EdgeStep::default());
        assert_eq!(e.tick(0.0, BOTH, 1.0), EdgeStep::default());
        assert_eq!(e.tick(f32::NAN, BOTH, 2.0), EdgeStep::default());
    }

    #[test]
    fn held_past_the_top_scrolls_one_row_at_once_then_at_its_rate() {
        let mut e = EdgeScroll::default();
        let s = e.tick(-8.0, BOTH, 0.0);
        assert_eq!(
            s,
            EdgeStep {
                rows: -1,
                repaint: Some(ms(125))
            }
        );
        let mut total = 0;
        for i in 1..=8 {
            let s = e.tick(-8.0, BOTH, f64::from(i) * 0.125);
            assert_eq!(s.rows, -1, "frame {i}");
            assert_eq!(s.repaint, Some(ms(125)), "frame {i}");
            total += s.rows;
        }
        assert_eq!(total, -8);
    }

    #[test]
    fn farther_past_scrolls_faster_up_to_the_cap() {
        assert_eq!(edge_rate(0.0), 4.0);
        assert_eq!(edge_rate(8.0), 8.0);
        for far in [112.0, 10_000.0, f32::INFINITY] {
            assert_eq!(edge_rate(far), 60.0, "{far}");
        }
        let mut last = 0.0;
        for d in 0..400_u16 {
            let r = edge_rate(f32::from(d));
            assert!(r >= last, "{d}");
            last = r;
        }
    }

    #[test]
    fn a_long_gap_between_frames_scrolls_at_most_a_quarter_of_a_second() {
        let mut e = EdgeScroll::default();
        assert_eq!(e.tick(-1e4, BOTH, 0.0).rows, -1);
        assert_eq!(e.tick(-1e4, BOTH, 5.0).rows, -15);
    }

    #[test]
    fn with_no_room_that_way_nothing_scrolls_or_repaints() {
        let mut e = EdgeScroll::default();
        let none = Room {
            up: false,
            down: true,
        };
        assert_eq!(e.tick(-50.0, none, 0.0), EdgeStep::default());
        assert_eq!(e.tick(-50.0, none, 1.0), EdgeStep::default());
        assert_eq!(e.tick(-50.0, BOTH, 2.0).rows, -1);
    }

    #[test]
    fn past_the_bottom_scrolls_down() {
        let mut e = EdgeScroll::default();
        assert_eq!(e.tick(8.0, BOTH, 0.0).rows, 1);
        assert_eq!(e.tick(8.0, BOTH, 0.125).rows, 1);
        assert_eq!(e.tick(8.0, BOTH, 0.25).rows, 1);
    }

    #[test]
    fn crossing_to_the_other_edge_starts_again() {
        let mut e = EdgeScroll::default();
        assert_eq!(e.tick(-8.0, BOTH, 0.0).rows, -1);
        assert_eq!(e.tick(-8.0, BOTH, 0.125).rows, -1);
        assert_eq!(e.tick(8.0, BOTH, 0.1875).rows, 1);
        assert_eq!(e.tick(8.0, BOTH, 0.25).rows, 0);
        assert_eq!(e.tick(8.0, BOTH, 0.3125).rows, 1);
    }

    #[test]
    fn the_longest_frame_counted_is_the_longest_repaint_asked_for() {
        assert_eq!(EDGE_MAX_DT, 1.0 / f64::from(EDGE_MIN_RATE));
    }

    #[test]
    fn a_drag_paced_by_its_own_repaints_scrolls_at_its_slowest_rate() {
        let mut e = EdgeScroll::default();
        let (mut now, mut total) = (0.0_f64, 0);
        let mut s = e.tick(-0.5, BOTH, now);
        total += s.rows;
        while now < 10.0 {
            now += s.repaint.expect("past an edge with room").as_secs_f64();
            s = e.tick(-0.5, BOTH, now);
            total += s.rows;
        }
        // 4.25 rows a second at 0.5 points past, for `now` seconds, and the
        // entry row.
        let expected = 1.0 + 4.25 * now;
        let rows = f64::from(-total);
        assert!(
            (rows - expected).abs() <= 2.0,
            "{rows} rows, not {expected}"
        );
    }

    #[test]
    fn a_clock_that_stands_still_or_goes_back_scrolls_no_more() {
        let mut e = EdgeScroll::default();
        assert_eq!(e.tick(-8.0, BOTH, 1.0).rows, -1);
        for now in [1.0, 0.5, -3.0, f64::NAN] {
            let s = e.tick(-8.0, BOTH, now);
            assert_eq!(s.rows, 0, "{now}");
            assert!(s.repaint.is_some(), "{now}");
        }
        // Back at the time of the first tick: no time has passed since.
        assert_eq!(e.tick(-8.0, BOTH, 1.0).rows, 0);
        for past in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY] {
            let _ = e.tick(past, BOTH, 2.0);
        }
    }

    #[test]
    fn past_edge_at_nan_and_on_each_edge_gives_0() {
        assert_eq!(past_edge(f32::NAN, 10.0, 90.0), 0.0);
        assert_eq!(past_edge(10.0, 10.0, 90.0), 0.0);
        assert_eq!(past_edge(90.0, 10.0, 90.0), 0.0);
        assert_eq!(past_edge(4.0, 10.0, 90.0), -6.0);
        assert_eq!(past_edge(95.0, 10.0, 90.0), 5.0);
    }
}
