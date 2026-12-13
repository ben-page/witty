//! The mouse wheel over the tab bar (`tabs.wheel_switches`): how many
//! notches a frame's wheel events make, and the tab they step to.
//!
//! Notches come from the raw wheel events, not egui's smoothed scroll,
//! so a notch steps in the frame it arrives: a `Line` is a notch, a `Page`
//! is a notch, and `Point`s count one notch per `notch_points` (egui's own
//! line, `line_scroll_speed`). Only a plain vertical wheel counts: no
//! modifier held (egui turns Shift+wheel into a sideways scroll, which
//! scrolls the bar) and more vertical than sideways. Down is the next tab.

use egui::{Event, MouseWheelUnit};
use jetty_protocol::{TabId, TabView};

use crate::command::tab_index;
use crate::pointer::WheelAccum;

/// The notches the plain vertical wheel events among `events` make,
/// positive toward the next tab (wheel down); `notch_points` is a notch's
/// worth of `Point` movement.
pub(super) fn wheel_notches(events: &[Event], notch_points: f32) -> f32 {
    let mut notches = 0.0;
    for e in events {
        let &Event::MouseWheel {
            unit,
            delta,
            modifiers,
            ..
        } = e
        else {
            continue;
        };
        if modifiers.any() || !delta.is_finite() || delta.y.abs() <= delta.x.abs() {
            continue;
        }
        // egui's wheel down is a negative y: the content moves up.
        notches -= match unit {
            MouseWheelUnit::Point => delta.y / notch_points.max(1.0),
            MouseWheelUnit::Line | MouseWheelUnit::Page => delta.y,
        };
    }
    notches
}

/// What the wheel keeps between frames: the fraction of a notch not yet
/// stepped, and the tab it last picked before the server answered.
#[derive(Default)]
pub(super) struct TabWheel {
    /// The notch fraction (touchpads).
    accum: WheelAccum,
    /// The last pick: the active tab it stepped from, and the tab it
    /// picked. While the active tab is still `from` (the server has not
    /// answered) and `to` is still open, the next notch steps from `to`.
    pending: Option<(TabId, TabId)>,
}

impl TabWheel {
    /// Adds `notches` and returns the tab they step to from the active tab
    /// (`tabs[active]`, or the tab picked before the server answered),
    /// stopping at the first and last tab: notches past an end are dropped.
    /// `None` when no whole notch is due, the step goes nowhere, or
    /// `active` is out of range.
    pub(super) fn step(&mut self, notches: f32, tabs: &[TabView], active: usize) -> Option<TabId> {
        let from = tabs.get(active)?.id;
        // The server answered, a click chose another tab, or the picked tab
        // closed: step from the active tab.
        let picked = self
            .pending
            .filter(|&(was, _)| was == from)
            .and_then(|(_, to)| tab_index(tabs, to));
        if picked.is_none() {
            self.pending = None;
        }
        let base = picked.unwrap_or(active);
        let n = self.accum.add(notches);
        if n == 0 {
            return None;
        }
        let last = tabs.len() - 1;
        let to = if n > 0 {
            base.saturating_add(n.unsigned_abs() as usize).min(last)
        } else {
            base.saturating_sub(n.unsigned_abs() as usize)
        };
        if to == base {
            return None;
        }
        let id = tabs.get(to)?.id;
        self.pending = Some((from, id));
        Some(id)
    }

    /// The pointer left the bar: the notch fraction is dropped.
    pub(super) fn leave(&mut self) {
        self.accum = WheelAccum::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Modifiers, MouseWheelSource, TouchPhase, Vec2, vec2};

    fn wheel(unit: MouseWheelUnit, delta: Vec2, modifiers: Modifiers) -> Event {
        Event::MouseWheel {
            unit,
            delta,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers,
        }
    }

    fn plain(unit: MouseWheelUnit, delta: Vec2) -> Event {
        wheel(unit, delta, Modifiers::NONE)
    }

    /// Tabs with ids 1 to 4.
    fn four() -> Vec<TabView> {
        ids(&[1, 2, 3, 4])
    }

    fn ids(ids: &[u64]) -> Vec<TabView> {
        ids.iter()
            .map(|&i| {
                let mut v = TabView::default();
                v.id = TabId::from(i);
                v
            })
            .collect()
    }

    fn tab(id: u64) -> TabId {
        TabId::from(id)
    }

    #[test]
    fn wheel_notches_counts_plain_vertical_notches() {
        use MouseWheelUnit::{Line, Page, Point};
        let n = |e: Event| wheel_notches(&[e], 40.0);
        assert_eq!(n(plain(Line, vec2(0.0, -1.0))), 1.0);
        assert_eq!(n(plain(Line, vec2(0.0, 2.0))), -2.0);
        assert_eq!(n(plain(Point, vec2(0.0, -40.0))), 1.0);
        assert_eq!(n(plain(Point, vec2(0.0, -10.0))), 0.25);
        assert_eq!(n(plain(Page, vec2(0.0, -1.0))), 1.0);
        let two = [plain(Line, vec2(0.0, -1.0)), plain(Point, vec2(0.0, -20.0))];
        assert_eq!(wheel_notches(&two, 40.0), 1.5, "two events in a frame add");
    }

    #[test]
    fn wheel_notches_ignores_what_is_not_a_plain_vertical_wheel() {
        use MouseWheelUnit::Line;
        let down = vec2(0.0, -1.0);
        let n = |e: Event| wheel_notches(&[e], 40.0);
        for m in [Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT] {
            assert_eq!(n(wheel(Line, down, m)), 0.0, "{m:?} held");
        }
        assert_eq!(n(plain(Line, vec2(-3.0, -1.0))), 0.0, "sideways-dominant");
        assert_eq!(n(plain(Line, vec2(0.0, f32::NAN))), 0.0, "NaN");
        assert_eq!(n(plain(Line, vec2(f32::NAN, -1.0))), 0.0, "NaN sideways");
        assert_eq!(n(plain(Line, vec2(0.0, f32::INFINITY))), 0.0, "infinite");
        assert_eq!(
            n(plain(Line, vec2(0.0, f32::NEG_INFINITY))),
            0.0,
            "infinite"
        );
        for phase in [TouchPhase::Start, TouchPhase::End] {
            let e = Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: Vec2::ZERO,
                phase,
                source: MouseWheelSource::Trackpad,
                modifiers: Modifiers::NONE,
            };
            assert_eq!(n(e), 0.0, "{phase:?}");
        }
        assert_eq!(n(Event::PointerGone), 0.0);
        assert_eq!(n(Event::Zoom(2.0)), 0.0);
    }

    #[test]
    fn a_notch_steps_one_tab_and_stops_at_the_ends() {
        let tabs = four();
        assert_eq!(TabWheel::default().step(1.0, &tabs, 0), Some(tab(2)));
        assert_eq!(TabWheel::default().step(1.0, &tabs, 3), None);
        assert_eq!(TabWheel::default().step(-1.0, &tabs, 0), None);
        assert_eq!(TabWheel::default().step(-1.0, &tabs, 3), Some(tab(3)));
    }

    #[test]
    fn overshoot_at_the_end_is_dropped() {
        let tabs = four();
        let mut w = TabWheel::default();
        assert_eq!(w.step(5.0, &tabs, 3), None);
        assert_eq!(w.step(-1.0, &tabs, 3), Some(tab(3)));
    }

    #[test]
    fn fractions_add_up() {
        let tabs = four();
        let mut w = TabWheel::default();
        assert_eq!(w.step(0.5, &tabs, 0), None);
        assert_eq!(w.step(0.5, &tabs, 0), Some(tab(2)));
    }

    #[test]
    fn leaving_the_bar_drops_the_fraction() {
        let tabs = four();
        let mut w = TabWheel::default();
        assert_eq!(w.step(0.9, &tabs, 0), None);
        w.leave();
        assert_eq!(w.step(0.2, &tabs, 0), None);
    }

    #[test]
    fn notches_before_the_answer_each_count() {
        let tabs = four();
        let mut w = TabWheel::default();
        assert_eq!(w.step(1.0, &tabs, 0), Some(tab(2)));
        // The server has not answered: tab 1 is still active.
        assert_eq!(w.step(1.0, &tabs, 0), Some(tab(3)));
        assert_eq!(w.step(-1.0, &tabs, 0), Some(tab(2)));
    }

    #[test]
    fn the_answer_or_a_click_resets_the_base() {
        let tabs = four();
        // The answer: the picked tab 3 is active.
        let mut w = TabWheel::default();
        assert_eq!(w.step(1.0, &tabs, 0), Some(tab(2)));
        assert_eq!(w.step(1.0, &tabs, 0), Some(tab(3)));
        assert_eq!(w.step(1.0, &tabs, 2), Some(tab(4)));
        // A click elsewhere: from tab 2, the wheel picks tab 3, then a
        // click makes tab 1 active.
        let mut w = TabWheel::default();
        assert_eq!(w.step(1.0, &tabs, 1), Some(tab(3)));
        assert_eq!(w.step(1.0, &tabs, 0), Some(tab(2)));
    }

    #[test]
    fn a_closed_target_is_forgotten() {
        let mut w = TabWheel::default();
        assert_eq!(w.step(2.0, &four(), 0), Some(tab(3)));
        // Tab 3 closes before the answer: the step is from the active tab.
        assert_eq!(w.step(1.0, &ids(&[1, 2, 4]), 0), Some(tab(2)));
    }

    #[test]
    fn an_active_index_out_of_range_steps_nowhere() {
        let mut w = TabWheel::default();
        assert_eq!(w.step(1.0, &four(), 4), None);
        assert_eq!(w.step(-1.0, &four(), usize::MAX), None);
        assert_eq!(w.step(1.0, &[], 0), None);
    }
}
