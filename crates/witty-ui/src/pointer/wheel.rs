//! The wheel rule of a terminal pane: what a wheel movement does (report it,
//! send alternate-scroll steps, or scroll the scrollback) and the remainder
//! of fractional touchpad movement.

use witty_protocol::{Modes, MouseMode};

/// Lines scrolled (or wheel steps sent) per wheel notch.
pub const LINES_PER_NOTCH: i32 = 3;

/// What a wheel movement over a terminal does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelAction {
    /// Report wheel buttons to the application (`count` notches).
    Report {
        /// Toward older lines (wheel up).
        up: bool,
        /// Notches.
        count: u32,
    },
    /// Send wheel steps the engine turns into arrow keys (alternate screen
    /// with mouse reporting off, when the program allows alternate scroll).
    AlternateScroll {
        /// Toward older lines (wheel up).
        up: bool,
        /// Number of wheel steps.
        count: u32,
    },
    /// Scroll the viewport by this many lines (positive: toward older lines).
    Scroll(i32),
}

/// The wheel rule. While select mode is on in this terminal (`select_mode`)
/// the wheel never reaches the program: the main screen scrolls the
/// scrollback ([`LINES_PER_NOTCH`] lines per notch, whatever the mouse mode
/// and Shift), the alternate screen does nothing. Otherwise, with mouse
/// reporting on and Shift not held, report the wheel. With reporting off on
/// the alternate screen, send [`LINES_PER_NOTCH`] wheel steps per notch for
/// the engine's alternate scroll. With reporting on,
/// Shift held and the alternate screen, do nothing: the engine's alternate
/// scroll only runs with reporting off, so steps would reach the program as
/// shifted wheel reports. Otherwise scroll the scrollback. `notches` > 0 is
/// wheel up; zero notches do nothing.
#[must_use]
pub fn wheel_action(
    modes: Modes,
    shift: bool,
    select_mode: bool,
    notches: i32,
) -> Option<WheelAction> {
    if notches == 0 {
        return None;
    }
    let up = notches > 0;
    let count = notches.unsigned_abs();
    let reporting = modes.mouse != MouseMode::Off;
    Some(if select_mode {
        if modes.alt_screen {
            return None;
        }
        WheelAction::Scroll(notches.saturating_mul(LINES_PER_NOTCH))
    } else if reporting && !shift {
        WheelAction::Report { up, count }
    } else if modes.alt_screen && reporting {
        return None;
    } else if modes.alt_screen {
        WheelAction::AlternateScroll {
            up,
            count: count.saturating_mul(LINES_PER_NOTCH.unsigned_abs()),
        }
    } else {
        WheelAction::Scroll(notches.saturating_mul(LINES_PER_NOTCH))
    })
}

/// Accumulates fractional wheel movement (touchpads) into whole notches.
#[derive(Debug, Default)]
pub struct WheelAccum(f32);

impl WheelAccum {
    /// Adds `notches` (fractional) and returns the whole notches now due.
    pub fn add(&mut self, notches: f32) -> i32 {
        if !notches.is_finite() {
            return 0;
        }
        self.0 += notches;
        let whole = self.0.trunc();
        self.0 -= whole;
        // Bounded: a frame's wheel movement is a handful of notches.
        #[allow(clippy::cast_possible_truncation)]
        let n = whole.clamp(-1000.0, 1000.0) as i32;
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modes(mouse: MouseMode, alt_screen: bool) -> Modes {
        let mut m = Modes::default();
        m.mouse = mouse;
        m.alt_screen = alt_screen;
        m
    }

    #[test]
    fn wheel_reports_when_the_app_asks_and_shift_is_up() {
        let m = modes(MouseMode::Click, true);
        assert_eq!(
            wheel_action(m, false, false, 2),
            Some(WheelAction::Report { up: true, count: 2 })
        );
        // Shift on the alternate screen with reporting on: the engine's
        // alternate scroll would not run, so nothing is sent.
        assert_eq!(wheel_action(m, true, false, -1), None);
        // Shift on the main screen still scrolls the scrollback.
        let main = modes(MouseMode::Click, false);
        assert_eq!(
            wheel_action(main, true, false, 1),
            Some(WheelAction::Scroll(3))
        );
    }

    #[test]
    fn wheel_scrolls_the_scrollback_on_the_main_screen() {
        let m = modes(MouseMode::Off, false);
        assert_eq!(
            wheel_action(m, false, false, 1),
            Some(WheelAction::Scroll(3))
        );
        assert_eq!(
            wheel_action(m, false, false, -2),
            Some(WheelAction::Scroll(-6))
        );
        assert_eq!(wheel_action(m, false, false, 0), None);
        let m = modes(MouseMode::Off, true);
        assert_eq!(
            wheel_action(m, false, false, 1),
            Some(WheelAction::AlternateScroll { up: true, count: 3 })
        );
    }

    #[test]
    fn in_select_mode_the_wheel_never_reaches_the_program() {
        for mouse in [MouseMode::Off, MouseMode::Click, MouseMode::Motion] {
            for shift in [false, true] {
                let main = modes(mouse, false);
                assert_eq!(
                    wheel_action(main, shift, true, 1),
                    Some(WheelAction::Scroll(3)),
                    "{mouse:?} shift {shift}"
                );
                assert_eq!(
                    wheel_action(main, shift, true, -2),
                    Some(WheelAction::Scroll(-6))
                );
                assert_eq!(wheel_action(main, shift, true, 0), None);
                let alt = modes(mouse, true);
                assert_eq!(wheel_action(alt, shift, true, 1), None, "{mouse:?} alt");
                assert_eq!(wheel_action(alt, shift, true, -1), None);
                assert_eq!(wheel_action(alt, shift, true, 0), None);
            }
        }
    }

    #[test]
    fn wheel_accumulates_fractions() {
        let mut w = WheelAccum::default();
        assert_eq!(w.add(0.4), 0);
        assert_eq!(w.add(0.4), 0);
        assert_eq!(w.add(0.4), 1);
        assert_eq!(w.add(-1.5), -1);
        assert_eq!(w.add(-0.4), 0);
        assert_eq!(w.add(-0.4), -1);
    }
}
