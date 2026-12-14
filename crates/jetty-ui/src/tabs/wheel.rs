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
//! its modifiers the way egui does, wherever the pointer is (off the bar
//! its events update the latch and nothing else, see
//! [`TabWheel::leave`]): `Start` takes the event's, each later event adds
//! its own (a modifier let go mid gesture stays held, one pressed
//! joins), and `End` or `Cancel` clears them. Every event inside the gesture
//! counts with the latched modifiers, so Shift released mid swipe does not
//! turn the rest of the swipe into notches. Outside a gesture (a mouse wheel
//! sends only `Move`) an event counts with its own modifiers. A `Start`
//! event only latches; its delta counts for nothing, as in egui. Like egui, a
//! gesture with no event for a second (a trackpad) or 150 ms (anything else)
//! is over, for a platform that never sends `End`.
//!
//! Every notch moves one tab from the latest tab the window picked, while
//! the server has not yet caught up with that pick, and from the active tab
//! its view shows once it has (or once the picked tab is gone from the
//! view). The window sends a `Sync` right after each `SelectTab` it sends,
//! whatever gave it (a notch, a click on the bar, a key, a menu, the
//! palette), and records the pick with the `Sync`'s id ([`TabWheel::sent`]);
//! the server's `Synced` with that id or a later one, written after the view
//! its `SelectTab` caused, ends the pick ([`TabWheel::synced`]); a `Synced`
//! never comes only when the connection ends first (a server that refuses
//! the `Sync`, the window's backlog over budget, drops the connection), and
//! the reconnect forgets the pick. Only the latest
//! pick is kept: a later pick is newer than every earlier one, and the
//! server answers in order. The pick is forgotten when the window shows
//! another workspace or reconnects (see `app::windows`).

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase, Vec2};
use jetty_protocol::{TabId, TabView};

use crate::command::tab_index;
use crate::pointer::WheelAccum;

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
/// stepped, the touchpad gesture's latched modifiers, and the latest tab
/// the window picked, until the server has caught up with it.
#[derive(Default)]
pub(super) struct TabWheel {
    /// The notch fraction (touchpads).
    accum: WheelAccum,
    /// The touchpad gesture's latched modifiers.
    gesture: Gesture,
    /// The latest tab the window picked, with the id of the `Sync` sent
    /// after it; none once the server has caught up with it.
    pick: Option<(TabId, u64)>,
}

impl TabWheel {
    /// Adds `notches` and returns the tab they step to, stopping at the
    /// first and last tab: notches past an end are dropped. The step is from
    /// the latest pick the server has not caught up with, while its tab is
    /// in `tabs`, or else from the active tab (`tabs[active]`). The tab
    /// returned is no pick until the window sends it ([`TabWheel::sent`]).
    /// `None` when no whole notch is due, the step goes nowhere, or `active`
    /// is out of range.
    pub(super) fn step(&mut self, notches: f32, tabs: &[TabView], active: usize) -> Option<TabId> {
        tabs.get(active)?;
        let base = self
            .pick
            .and_then(|(tab, _)| tab_index(tabs, tab))
            .unwrap_or(active);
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
        Some(tabs.get(to)?.id)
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

    /// The pointer is off the bar this frame: the notch fraction is
    /// dropped, and the frame's wheel `events` at input time `now` only
    /// update the touchpad gesture's latch, so a gesture that began off the
    /// bar, or ends off it, is latched as egui latches it. The pick stays:
    /// it is recorded where the window sends it and ended by the server's
    /// `Synced`, wherever the pointer is. It scans the events once and
    /// allocates nothing.
    pub(super) fn leave(&mut self, events: &[Event], now: f64) {
        self.accum = WheelAccum::default();
        for e in events {
            if let &Event::MouseWheel {
                phase,
                source,
                modifiers,
                ..
            } = e
            {
                self.gesture.event(now, phase, source, modifiers);
            }
        }
    }

    /// The window sent `SelectTab` for `tab`, then `Sync` with `id`: `tab`
    /// is the latest pick until a `Synced` with `id` or a later one.
    pub(super) fn sent(&mut self, tab: TabId, id: u64) {
        self.pick = Some((tab, id));
    }

    /// The server sent `Synced` with `id`: it has caught up with every pick
    /// whose `Sync` had that id or an earlier one, and the view it sent
    /// before shows their answers.
    pub(super) fn synced(&mut self, id: u64) {
        if self.pick.is_some_and(|(_, sync)| sync <= id) {
            self.pick = None;
        }
    }

    /// Forgets the pick: the window shows another workspace, or another
    /// server's.
    pub(super) fn forget(&mut self) {
        self.pick = None;
    }

    /// The latest pick the server has not caught up with.
    #[cfg(test)]
    pub(super) fn pick(&self) -> Option<TabId> {
        self.pick.map(|(tab, _)| tab)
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
    fn a_gesture_begun_off_the_bar_is_latched() {
        let mut w = TabWheel::default();
        let shift = touch(TouchPhase::Start, Vec2::ZERO, Modifiers::SHIFT);
        w.leave(std::slice::from_ref(&shift), 0.0);
        // On the bar, Shift let go: still latched.
        let mv = touch(TouchPhase::Move, DOWN, NONE);
        assert_eq!(frame(&mut w, 0.01, std::slice::from_ref(&mv)), None);
    }

    #[test]
    fn a_gesture_ended_off_the_bar_clears_the_latch() {
        let mut w = TabWheel::default();
        let shift = touch(TouchPhase::Start, Vec2::ZERO, Modifiers::SHIFT);
        assert_eq!(frame(&mut w, 0.0, std::slice::from_ref(&shift)), None);
        w.leave(&[touch(TouchPhase::End, Vec2::ZERO, NONE)], 0.01);
        // A bare Move back on the bar counts with its own modifiers.
        let mv = touch(TouchPhase::Move, DOWN, NONE);
        assert_eq!(frame(&mut w, 0.02, std::slice::from_ref(&mv)), Some(tab(2)));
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
        w.leave(&[], 0.0);
        assert_eq!(w.step(0.2, &tabs, 0), None);
    }

    /// A frame with `tabs[active]` active: steps `w` by `notches` and
    /// records the pick as sent with `Sync` id `sync`, as the window does;
    /// returns the pick.
    fn notch(
        w: &mut TabWheel,
        notches: f32,
        tabs: &[TabView],
        active: usize,
        sync: u64,
    ) -> Option<TabId> {
        let pick = w.step(notches, tabs, active)?;
        w.sent(pick, sync);
        Some(pick)
    }

    #[test]
    fn notches_before_the_server_catches_up_each_count() {
        // Tabs A to F (ids 1 to 6): down, down, up, then down while the
        // server's views trail (the active tab of each frame).
        let tabs = ids(&[1, 2, 3, 4, 5, 6]);
        let mut w = TabWheel::default();
        let mut picked = Vec::new();
        for (sync, (active, n)) in (1..).zip([(0, 1.0), (0, 1.0), (0, -1.0), (1, 1.0), (2, 1.0)]) {
            picked.extend(notch(&mut w, n, &tabs, active, sync));
        }
        assert_eq!(picked, [2, 3, 2, 3, 4].map(tab), "each from the last");
    }

    #[test]
    fn once_the_server_catches_up_the_step_is_from_the_active_tab() {
        let tabs = four();
        let mut w = TabWheel::default();
        assert_eq!(notch(&mut w, 1.0, &tabs, 0, 1), Some(tab(2)));
        assert_eq!(notch(&mut w, 1.0, &tabs, 0, 2), Some(tab(3)));
        // The server has caught up, and another client made tab 1 active.
        w.synced(2);
        assert_eq!(w.pick(), None);
        assert_eq!(notch(&mut w, 1.0, &tabs, 0, 3), Some(tab(2)));
    }

    #[test]
    fn an_older_barrier_leaves_a_newer_pick() {
        let tabs = four();
        let mut w = TabWheel::default();
        w.sent(tab(2), 1);
        w.sent(tab(3), 2);
        w.synced(1);
        assert_eq!(w.pick(), Some(tab(3)));
        assert_eq!(w.step(1.0, &tabs, 1), Some(tab(4)));
    }

    #[test]
    fn a_later_barrier_ends_every_earlier_pick() {
        let mut w = TabWheel::default();
        // Only the latest pick is kept: its `Synced` answers the earlier one too.
        w.sent(tab(2), 1);
        w.sent(tab(3), 2);
        w.synced(2);
        assert_eq!(w.pick(), None);
    }

    #[test]
    fn a_notch_before_a_clicks_barrier_steps_from_the_clicked_tab() {
        let tabs = four();
        let mut w = TabWheel::default();
        // A click on tab 3 while tab 1 is active.
        w.sent(tab(3), 1);
        assert_eq!(notch(&mut w, 1.0, &tabs, 0, 2), Some(tab(4)));
    }

    #[test]
    fn a_key_pick_mid_spin_is_stepped_from() {
        let tabs = ids(&[1, 2, 3, 4, 5, 6, 7, 8]);
        let mut w = TabWheel::default();
        assert_eq!(notch(&mut w, 1.0, &tabs, 0, 1), Some(tab(2)));
        assert_eq!(notch(&mut w, 1.0, &tabs, 0, 2), Some(tab(3)));
        // A key picks tab 6; the server's views show the wheel's picks.
        w.sent(tab(6), 3);
        assert_eq!(notch(&mut w, 1.0, &tabs, 2, 4), Some(tab(7)));
    }

    #[test]
    fn a_pick_whose_tab_closed_steps_from_the_active_tab() {
        let mut w = TabWheel::default();
        assert_eq!(notch(&mut w, 2.0, &four(), 0, 1), Some(tab(3)));
        // Tab 3 closes before the server catches up.
        assert_eq!(w.step(1.0, &ids(&[1, 2, 4]), 0), Some(tab(2)));
    }

    #[test]
    fn leaving_the_bar_keeps_the_pick() {
        let tabs = four();
        let mut w = TabWheel::default();
        assert_eq!(notch(&mut w, 1.0, &tabs, 0, 1), Some(tab(2)));
        w.leave(&[], 0.0);
        assert_eq!(notch(&mut w, 1.0, &tabs, 0, 2), Some(tab(3)));
    }

    #[test]
    fn forgetting_drops_the_pick() {
        let tabs = four();
        let mut w = TabWheel::default();
        w.sent(tab(3), 1);
        w.forget();
        assert_eq!(w.step(1.0, &tabs, 0), Some(tab(2)));
    }

    #[test]
    fn an_active_index_out_of_range_steps_nowhere() {
        let mut w = TabWheel::default();
        assert_eq!(w.step(1.0, &four(), 4), None);
        assert_eq!(w.step(-1.0, &four(), usize::MAX), None);
        assert_eq!(w.step(1.0, &[], 0), None);
    }
}
