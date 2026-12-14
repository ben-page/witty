//! The mouse wheel over the tab bar (`tabs.wheel_switches`): how many
//! notches a frame's wheel events make, and the tab they step to.
//!
//! Notches come from the raw wheel events, not egui's smoothed scroll,
//! so a notch steps in the frame it arrives: a `Line` is a notch, a `Page`
//! is a notch, and `Point`s count one notch per `notch_points` (egui's own
//! line, `line_scroll_speed`). Only a plain vertical wheel counts: a frame
//! with any wheel event that has a modifier held (egui turns Shift+wheel
//! into a sideways scroll, which scrolls the bar) or is no more vertical
//! than sideways is a sideways scroll, not a turn, and drops the notch
//! fraction, so a touchpad swipe's slightly vertical start or end cannot
//! finish a notch. Down is the next tab.
//!
//! A touchpad gesture (`TouchPhase::Start` to `End` or `Cancel`) latches
//! its modifiers the way egui does: `Start` takes the event's, each later
//! event adds its own (a modifier let go mid gesture stays held, one pressed
//! joins), and `End` or `Cancel` clears them. Every event inside the gesture
//! counts with the latched modifiers, so Shift released mid swipe does not
//! turn the rest of the swipe into notches. Outside a gesture (a mouse wheel
//! sends only `Move`) an event counts with its own modifiers. A `Start`
//! event only latches; its delta counts for nothing, as in egui. Like egui, a
//! gesture with no event for a second (a trackpad) or 150 ms (anything else)
//! is over, for a platform that never sends `End`.
//!
//! Every notch moves one tab, however far the server's answers trail: the
//! wheel keeps its picks in flight, oldest first, and the active tab they
//! stepped on from. The server answers in order, so an active tab that is
//! one of the picks answers it and every pick before it; while picks are
//! left, the next notch steps from the latest. Past [`IN_FLIGHT`] picks the
//! oldest are dropped but counted: while any are, an active tab that is
//! none of the kept picks answers the oldest dropped one. Any other active
//! tab (a key) forgets them, as does a command the bar itself gives (a
//! click, a drop; see `tabs::tab_bar`).

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2};
use jetty_protocol::{TabId, TabView};

use crate::command::tab_index;
use crate::pointer::WheelAccum;

/// The most picks [`TabWheel`] keeps in flight; past it the oldest is
/// dropped (and counted, see [`TabWheel::answered`]).
const IN_FLIGHT: usize = 8;

/// How long a trackpad gesture may rest between events before it is over
/// (egui's `RESTING_FINGER_TIMEOUT`), in seconds.
const RESTING_TIMEOUT: f64 = 1.0;

/// How long any other gesture may go without an event before it is over
/// (egui's `SCROLL_ACTION_TIMEOUT`), in seconds.
const GESTURE_TIMEOUT: f64 = 0.150;

/// The modifiers a touchpad gesture has latched, as egui keeps them: from
/// `Start` to `End` or `Cancel`, the union of the modifiers its events held.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Gesture {
    /// Whether a gesture is on, and if so what its last event was.
    on: Option<Last>,
    /// The modifiers latched while it is on.
    modifiers: Modifiers,
}

/// The last wheel event of a gesture.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Last {
    /// When it arrived (egui's input time, in seconds).
    time: f64,
    /// What drove it.
    source: MouseWheelSource,
}

impl Gesture {
    /// Ends the gesture when it has had no event for too long as of `now`.
    fn expire(&mut self, now: f64) {
        if let Some(last) = self.on {
            let limit = if last.source == MouseWheelSource::Trackpad {
                RESTING_TIMEOUT
            } else {
                GESTURE_TIMEOUT
            };
            if now - last.time > limit {
                *self = Self::default();
            }
        }
    }

    /// Takes the wheel event with `phase`, `source` and own `modifiers` at
    /// `now`; returns the modifiers it counts with.
    fn event(
        &mut self,
        now: f64,
        phase: TouchPhase,
        source: MouseWheelSource,
        modifiers: Modifiers,
    ) -> Modifiers {
        self.expire(now);
        let last = Last { time: now, source };
        match phase {
            TouchPhase::Start => {
                self.on = Some(last);
                self.modifiers = modifiers;
            }
            TouchPhase::Move => {
                if self.on.is_some() {
                    self.on = Some(last);
                    self.modifiers |= modifiers;
                } else {
                    return modifiers;
                }
            }
            TouchPhase::End | TouchPhase::Cancel => {
                *self = Self::default();
                return modifiers;
            }
        }
        self.modifiers
    }
}

/// The notches the wheel events among `events` make, positive toward the
/// next tab (wheel down); `notch_points` is a notch's worth of `Point`
/// movement. `None` when one of them is a sideways scroll: a modifier held
/// (latched for a touchpad gesture, in `gesture`, which every event updates
/// as of `now`), or no more vertical than sideways. A wheel event with no
/// movement, or a non-finite one, counts for nothing.
pub(super) fn wheel_notches(
    events: &[Event],
    notch_points: f32,
    gesture: &mut Gesture,
    now: f64,
) -> Option<f32> {
    let mut notches = 0.0;
    let mut sideways = false;
    for e in events {
        let &Event::MouseWheel {
            unit,
            delta,
            phase,
            source,
            modifiers,
        } = e
        else {
            continue;
        };
        let modifiers = gesture.event(now, phase, source, modifiers);
        // egui reads a gesture's `Start` for its modifiers only, never its delta.
        if sideways || phase == TouchPhase::Start || !delta.is_finite() || delta == Vec2::ZERO {
            continue;
        }
        if modifiers.any() || delta.y.abs() <= delta.x.abs() {
            // The rest still update the gesture, but count for nothing.
            sideways = true;
            continue;
        }
        // egui's wheel down is a negative y: the content moves up.
        notches -= match unit {
            MouseWheelUnit::Point => delta.y / notch_points.max(1.0),
            MouseWheelUnit::Line | MouseWheelUnit::Page => delta.y,
        };
    }
    (!sideways).then_some(notches)
}

/// What the wheel keeps between frames: the fraction of a notch not yet
/// stepped, and the tabs it picked that the server may not have answered.
#[derive(Default)]
pub(super) struct TabWheel {
    /// The notch fraction (touchpads).
    accum: WheelAccum,
    /// The touchpad gesture's latched modifiers.
    gesture: Gesture,
    /// The active tab the picks in flight stepped on from: the last one
    /// answered, or the tab the spin began on.
    from: Option<TabId>,
    /// The picks in flight, oldest first: the first `len` are set.
    picks: [Option<TabId>; IN_FLIGHT],
    /// How many of `picks` are set (at most [`IN_FLIGHT`]).
    len: usize,
    /// How many picks in flight were dropped, older than every kept one,
    /// for want of room: their answers are still due.
    dropped: usize,
}

impl TabWheel {
    /// Adds `notches` and returns the tab they step to, stopping at the
    /// first and last tab: notches past an end are dropped. The step is from
    /// the latest pick in flight, or from the active tab (`tabs[active]`)
    /// when none is left. An active tab that is a pick in flight answers it
    /// and the picks before it (see [`TabWheel::answered`] for a dropped
    /// pick's answer); an active tab that is neither a pick nor the tab they
    /// stepped on from (a key) forgets them, as does a latest pick that
    /// closed. `None` when no whole notch is due, the step
    /// goes nowhere, or `active` is out of range.
    pub(super) fn step(&mut self, notches: f32, tabs: &[TabView], active: usize) -> Option<TabId> {
        let now = tabs.get(active)?.id;
        if self.from != Some(now) {
            self.answered(now);
        }
        let going_on = self.picks[..self.len.min(IN_FLIGHT)]
            .last()
            .copied()
            .flatten()
            .and_then(|latest| tab_index(tabs, latest));
        if going_on.is_none() {
            self.forget();
        }
        let base = going_on.unwrap_or(active);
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
        if self.len == 0 {
            self.from = Some(now);
        }
        self.push(id);
        Some(id)
    }

    /// Steps by this frame's wheel `events` at input time `now` (see
    /// [`wheel_notches`]): a frame with a sideways or modified wheel event
    /// drops the fraction instead.
    pub(super) fn turn(
        &mut self,
        events: &[Event],
        notch_points: f32,
        now: f64,
        tabs: &[TabView],
        active: usize,
    ) -> Option<TabId> {
        if let Some(notches) = wheel_notches(events, notch_points, &mut self.gesture, now) {
            return self.step(notches, tabs, active);
        }
        self.accum = WheelAccum::default();
        None
    }

    /// The pointer left the bar: the notch fraction, the gesture's latched
    /// modifiers and the picks in flight are dropped (the keyboard may
    /// select tabs before it comes back). The latch goes because a gesture's
    /// `End` that arrives off the bar is never seen, and one that goes on
    /// when the pointer returns is read afresh, by its own modifiers.
    pub(super) fn leave(&mut self) {
        self.accum = WheelAccum::default();
        self.gesture = Gesture::default();
        self.forget();
    }

    /// Adds `id` as the latest pick in flight, dropping (and counting) the
    /// oldest when [`IN_FLIGHT`] are kept.
    fn push(&mut self, id: TabId) {
        if self.len >= IN_FLIGHT {
            self.picks.copy_within(1.., 0);
            self.len = IN_FLIGHT - 1;
            self.dropped = self.dropped.saturating_add(1);
        }
        if let Some(slot) = self.picks.get_mut(self.len) {
            *slot = Some(id);
            self.len += 1;
        }
    }

    /// The server answered with `now` active: a kept pick in flight and
    /// every pick before it (the dropped ones too) are done, and the rest
    /// step on from `now`. An active tab that is none of the kept picks
    /// answers the oldest dropped pick while any is due (the server answers
    /// in order, and the dropped picks are older than the kept ones); with
    /// none due it forgets them all.
    fn answered(&mut self, now: TabId) {
        let Some(k) = self
            .picks
            .iter()
            .take(self.len)
            .position(|&p| p == Some(now))
        else {
            if self.dropped > 0 {
                self.dropped -= 1;
                self.from = Some(now);
            } else {
                self.forget();
            }
            return;
        };
        let done = k + 1;
        self.picks.copy_within(done.., 0);
        self.len -= done;
        self.picks[self.len..].fill(None);
        self.dropped = 0;
        self.from = Some(now);
    }

    /// Forgets the picks in flight, the dropped ones too: the bar calls it
    /// when it gives a command itself (a click, a drop), so the next notch
    /// steps from the active tab the server shows.
    pub(super) fn forget(&mut self) {
        self.from = None;
        self.picks = [None; IN_FLIGHT];
        self.len = 0;
        self.dropped = 0;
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
        let n = |e: Event| wheel_notches(&[e], 40.0, &mut Gesture::default(), 0.0);
        assert_eq!(n(plain(Line, vec2(0.0, -1.0))), Some(1.0));
        assert_eq!(n(plain(Line, vec2(0.0, 2.0))), Some(-2.0));
        assert_eq!(n(plain(Point, vec2(0.0, -40.0))), Some(1.0));
        assert_eq!(n(plain(Point, vec2(0.0, -10.0))), Some(0.25));
        assert_eq!(n(plain(Page, vec2(0.0, -1.0))), Some(1.0));
        let two = [plain(Line, vec2(0.0, -1.0)), plain(Point, vec2(0.0, -20.0))];
        assert_eq!(
            wheel_notches(&two, 40.0, &mut Gesture::default(), 0.0),
            Some(1.5),
            "two events in a frame add"
        );
    }

    #[test]
    fn wheel_notches_ignores_what_is_not_a_wheel_turn() {
        use MouseWheelUnit::Line;
        let n = |e: Event| wheel_notches(&[e], 40.0, &mut Gesture::default(), 0.0);
        assert_eq!(n(plain(Line, vec2(0.0, f32::NAN))), Some(0.0), "NaN");
        assert_eq!(
            n(plain(Line, vec2(f32::NAN, -1.0))),
            Some(0.0),
            "NaN sideways"
        );
        assert_eq!(
            n(plain(Line, vec2(0.0, f32::INFINITY))),
            Some(0.0),
            "infinite"
        );
        assert_eq!(
            n(plain(Line, vec2(0.0, f32::NEG_INFINITY))),
            Some(0.0),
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
            assert_eq!(n(e), Some(0.0), "{phase:?}");
        }
        assert_eq!(n(Event::PointerGone), Some(0.0));
        assert_eq!(n(Event::Zoom(2.0)), Some(0.0));
    }

    #[test]
    fn a_sideways_or_modified_wheel_makes_the_frame_no_turn() {
        use MouseWheelUnit::{Line, Point};
        let down = vec2(0.0, -1.0);
        let n = |e: &[Event]| wheel_notches(e, 40.0, &mut Gesture::default(), 0.0);
        for m in [Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT] {
            assert_eq!(n(&[wheel(Line, down, m)]), None, "{m:?} held");
        }
        assert_eq!(n(&[plain(Line, vec2(-3.0, -1.0))]), None, "sideways");
        assert_eq!(n(&[plain(Line, vec2(1.0, -1.0))]), None, "diagonal");
        // A swipe's vertical-dominant event beside a sideways one.
        let swipe = [plain(Point, vec2(12.0, 0.5)), plain(Point, vec2(0.5, -6.0))];
        assert_eq!(n(&swipe), None, "one sideways event makes the frame none");
    }

    /// A wheel event in a touchpad gesture.
    fn touch(phase: TouchPhase, delta: Vec2, modifiers: Modifiers) -> Event {
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta,
            phase,
            source: MouseWheelSource::Trackpad,
            modifiers,
        }
    }

    /// One frame at time `t` over four tabs, tab 1 active.
    fn frame(w: &mut TabWheel, t: f64, events: &[Event]) -> Option<TabId> {
        w.turn(events, 40.0, t, &four(), 0)
    }

    const DOWN: Vec2 = vec2(0.0, -40.0);
    const NONE: Modifiers = Modifiers::NONE;

    #[test]
    fn shift_released_mid_gesture_is_still_held() {
        let mut w = TabWheel::default();
        let start = touch(TouchPhase::Start, Vec2::ZERO, Modifiers::SHIFT);
        let mv = touch(TouchPhase::Move, DOWN, NONE);
        let end = touch(TouchPhase::End, Vec2::ZERO, NONE);
        assert_eq!(frame(&mut w, 0.0, std::slice::from_ref(&start)), None);
        assert_eq!(
            frame(&mut w, 0.01, std::slice::from_ref(&mv)),
            None,
            "Shift latched"
        );
        assert_eq!(
            frame(&mut w, 0.02, std::slice::from_ref(&mv)),
            None,
            "still latched"
        );
        assert_eq!(frame(&mut w, 0.03, std::slice::from_ref(&end)), None);
        // The tail of the same frame as the move still counts as modified.
        let mut w = TabWheel::default();
        assert_eq!(
            frame(&mut w, 0.0, &[start.clone(), mv.clone(), end.clone()]),
            None,
            "one frame"
        );
    }

    #[test]
    fn a_gesture_with_no_modifier_counts() {
        let mut w = TabWheel::default();
        let start = touch(TouchPhase::Start, Vec2::ZERO, NONE);
        let mv = touch(TouchPhase::Move, DOWN, NONE);
        assert_eq!(frame(&mut w, 0.0, std::slice::from_ref(&start)), None);
        assert_eq!(frame(&mut w, 0.01, std::slice::from_ref(&mv)), Some(tab(2)));
    }

    #[test]
    fn a_start_events_delta_counts_for_nothing() {
        let mut w = TabWheel::default();
        let start = touch(TouchPhase::Start, DOWN, NONE);
        assert_eq!(frame(&mut w, 0.0, &[start]), None);
    }

    #[test]
    fn a_modifier_pressed_mid_gesture_joins_the_latch() {
        let mut w = TabWheel::default();
        let start = touch(TouchPhase::Start, Vec2::ZERO, NONE);
        assert_eq!(frame(&mut w, 0.0, std::slice::from_ref(&start)), None);
        let ctrl = touch(TouchPhase::Move, DOWN, Modifiers::CTRL);
        assert_eq!(frame(&mut w, 0.01, &[ctrl]), None);
        let plain = touch(TouchPhase::Move, DOWN, NONE);
        assert_eq!(frame(&mut w, 0.02, &[plain]), None, "Ctrl stays");
    }

    #[test]
    fn the_latch_clears_when_the_gesture_ends() {
        let tabs = four();
        for last in [TouchPhase::End, TouchPhase::Cancel] {
            let mut w = TabWheel::default();
            let shift = touch(TouchPhase::Start, Vec2::ZERO, Modifiers::SHIFT);
            assert_eq!(frame(&mut w, 0.0, std::slice::from_ref(&shift)), None);
            // The End arrives alone in a frame, with no movement.
            assert_eq!(frame(&mut w, 0.1, &[touch(last, Vec2::ZERO, NONE)]), None);
            // A bare Move, with no Start to reset the latch, counts.
            let mv = touch(TouchPhase::Move, DOWN, NONE);
            assert_eq!(w.turn(&[mv], 40.0, 0.2, &tabs, 0), Some(tab(2)), "{last:?}");
        }
    }

    #[test]
    fn a_wheel_outside_a_gesture_counts_with_its_own_modifiers() {
        let mut w = TabWheel::default();
        let shifted = wheel(MouseWheelUnit::Line, vec2(0.0, -1.0), Modifiers::SHIFT);
        assert_eq!(frame(&mut w, 0.0, &[shifted]), None);
        let plain = plain(MouseWheelUnit::Line, vec2(0.0, -1.0));
        assert_eq!(frame(&mut w, 0.01, &[plain]), Some(tab(2)), "no latch");
    }

    #[test]
    fn a_gesture_that_never_ends_expires() {
        let mut w = TabWheel::default();
        let shift = touch(TouchPhase::Start, Vec2::ZERO, Modifiers::SHIFT);
        assert_eq!(frame(&mut w, 0.0, std::slice::from_ref(&shift)), None);
        let mv = touch(TouchPhase::Move, DOWN, NONE);
        assert_eq!(
            frame(&mut w, 0.9, std::slice::from_ref(&mv)),
            None,
            "a resting finger"
        );
        let mut w = TabWheel::default();
        assert_eq!(frame(&mut w, 0.0, std::slice::from_ref(&shift)), None);
        assert_eq!(
            frame(&mut w, 1.5, std::slice::from_ref(&mv)),
            Some(tab(2)),
            "expired"
        );
    }

    #[test]
    fn leaving_the_bar_drops_the_latch() {
        let mut w = TabWheel::default();
        let shift = touch(TouchPhase::Start, Vec2::ZERO, Modifiers::SHIFT);
        assert_eq!(frame(&mut w, 0.0, std::slice::from_ref(&shift)), None);
        w.leave();
        // The gesture's End went unseen off the bar; a new one has a Start.
        let mv = touch(TouchPhase::Move, DOWN, NONE);
        assert_eq!(frame(&mut w, 0.01, std::slice::from_ref(&mv)), Some(tab(2)));
    }

    #[test]
    fn a_sideways_or_modified_wheel_drops_the_fraction() {
        use MouseWheelUnit::{Line, Point};
        let tabs = four();
        let swipe = [plain(Point, vec2(12.0, 0.5)), plain(Point, vec2(0.5, -6.0))];
        let shifted = [wheel(Line, vec2(0.0, -1.0), Modifiers::SHIFT)];
        for frame in [&swipe[..], &shifted[..]] {
            let mut w = TabWheel::default();
            // 0.9 of a notch down.
            assert_eq!(
                w.turn(&[plain(Point, vec2(0.0, -36.0))], 40.0, 0.0, &tabs, 0),
                None
            );
            assert_eq!(w.turn(frame, 40.0, 0.0, &tabs, 0), None, "{frame:?}");
            assert_eq!(
                w.turn(&[plain(Point, vec2(0.0, -8.0))], 40.0, 0.0, &tabs, 0),
                None,
                "the 0.9 is gone: {frame:?}"
            );
        }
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

    /// Steps `w` a notch a frame over `tabs`, the active index of each
    /// frame from `actives`; returns the tabs picked.
    fn spin(w: &mut TabWheel, tabs: &[TabView], actives: &[usize]) -> Vec<TabId> {
        actives
            .iter()
            .filter_map(|&a| w.step(1.0, tabs, a))
            .collect()
    }

    #[test]
    fn answers_trailing_a_spin_neither_repeat_nor_step_back() {
        // Tabs A to F (ids 1 to 6); one notch a frame, each answer three
        // frames behind its pick.
        let tabs = ids(&[1, 2, 3, 4, 5, 6]);
        let mut w = TabWheel::default();
        let picked = spin(&mut w, &tabs, &[0, 0, 0, 1, 2, 3, 4]);
        assert_eq!(picked, [2, 3, 4, 5, 6].map(tab), "every notch one tab");
        // The last answer: F is active, the in-flight picks are done.
        assert_eq!(w.step(-1.0, &tabs, 5), Some(tab(5)));
    }

    #[test]
    fn answers_trailing_a_spin_that_turns_back_are_taken_in_order() {
        // Tabs A to F (ids 1 to 6): down, down, up, then down while the
        // answers (B, C, B, C) trail three frames behind.
        let tabs = ids(&[1, 2, 3, 4, 5, 6]);
        let mut w = TabWheel::default();
        let mut picked = Vec::new();
        for (active, notch) in [
            (0, 1.0),
            (0, 1.0),
            (0, -1.0),
            (1, 1.0),
            (2, 1.0),
            (1, 1.0),
            (2, 1.0),
        ] {
            picked.extend(w.step(notch, &tabs, active));
        }
        assert_eq!(picked, [2, 3, 2, 3, 4, 5, 6].map(tab), "each from the last");
    }

    #[test]
    fn a_long_spin_keeps_its_latest_picks() {
        // Twelve tabs; ten notches before any answer, more than the
        // in-flight picks kept.
        let tabs = ids(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
        let mut w = TabWheel::default();
        let picked = spin(&mut w, &tabs, &[0; 10]);
        assert_eq!(picked, [2, 3, 4, 5, 6, 7, 8, 9, 10, 11].map(tab));
        // A recent pick's answer: the next notch steps from the latest.
        assert_eq!(w.step(1.0, &tabs, 7), Some(tab(12)));
    }

    #[test]
    fn answers_in_order_past_the_picks_kept_never_step_back() {
        // Twenty tabs; ten notches before any answer (two more than the
        // picks kept), then the answers arrive in order, one a frame, a
        // notch each frame.
        let tabs = ids(&(1..=20).collect::<Vec<_>>());
        let mut w = TabWheel::default();
        let actives: Vec<usize> = std::iter::repeat_n(0, 10).chain(1..10).collect();
        let picked = spin(&mut w, &tabs, &actives);
        let every: Vec<TabId> = (2..=20).map(tab).collect();
        assert_eq!(picked, every, "every notch one tab, none back");
    }

    #[test]
    fn leaving_the_bar_forgets_the_picks() {
        let tabs = four();
        let mut w = TabWheel::default();
        assert_eq!(w.step(1.0, &tabs, 0), Some(tab(2)));
        // Off the bar, the keyboard selects tab 2 then tab 1 again.
        w.leave();
        assert_eq!(w.step(1.0, &tabs, 0), Some(tab(2)));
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
