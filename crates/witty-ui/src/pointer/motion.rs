//! The motion rule of a terminal pane: whether pointer motion over it (or a
//! drag held for its program) is reported to its program.

use witty_protocol::MouseMode;

/// The motion rule. While select mode is on in this terminal (`select_mode`)
/// motion never reaches the program, a drag held for it included (its release
/// still does, so no button stays held). Otherwise a drag (`held`) is
/// reported with drag or motion reporting on; motion with no button held
/// only with motion reporting on and Shift not held (Shift keeps the pointer
/// Witty's).
#[must_use]
pub fn motion_reported(mode: MouseMode, held: bool, shift: bool, select_mode: bool) -> bool {
    if select_mode {
        return false;
    }
    match mode {
        MouseMode::Drag => held,
        MouseMode::Motion => held || !shift,
        MouseMode::Off | MouseMode::Click => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODES: [MouseMode; 4] = [
        MouseMode::Off,
        MouseMode::Click,
        MouseMode::Drag,
        MouseMode::Motion,
    ];

    #[test]
    fn motion_is_reported_as_the_program_asked() {
        for shift in [false, true] {
            assert!(motion_reported(MouseMode::Drag, true, shift, false));
            assert!(!motion_reported(MouseMode::Drag, false, shift, false));
            assert!(motion_reported(MouseMode::Motion, true, shift, false));
            for held in [false, true] {
                for mode in [MouseMode::Off, MouseMode::Click] {
                    assert!(!motion_reported(mode, held, shift, false), "{mode:?}");
                }
            }
        }
        // Shift keeps unheld motion Witty's; a held drag is the program's whatever Shift.
        assert!(motion_reported(MouseMode::Motion, false, false, false));
        assert!(!motion_reported(MouseMode::Motion, false, true, false));
    }

    #[test]
    fn in_select_mode_motion_never_reaches_the_program() {
        for mode in MODES {
            for held in [false, true] {
                for shift in [false, true] {
                    assert!(
                        !motion_reported(mode, held, shift, true),
                        "{mode:?} held {held} shift {shift}"
                    );
                }
            }
        }
    }
}
