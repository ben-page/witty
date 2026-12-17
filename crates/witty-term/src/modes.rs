//! Mode and cursor-shape translation between `witty-vt` and the protocol.

use witty_protocol::{CursorShape, Modes, MouseMode};
use witty_vt::{DecMode, Keypad, MouseEncoding, MouseTracking, ScreenKind, Terminal};

/// The modes a client needs for input encoding.
#[must_use]
pub(crate) fn modes_of(term: &Terminal) -> Modes {
    let modes = term.modes();
    Modes {
        app_cursor: modes.dec(DecMode::CursorKeys),
        app_keypad: modes.keypad() == Keypad::Application,
        bracketed_paste: modes.dec(DecMode::BracketedPaste),
        alt_screen: term.screen_kind() == ScreenKind::Alternate,
        mouse: match modes.mouse_tracking() {
            MouseTracking::Off => MouseMode::Off,
            // The client forwards presses and releases; the engine reports what mode 9 reports.
            MouseTracking::X10 | MouseTracking::Click => MouseMode::Click,
            MouseTracking::Drag => MouseMode::Drag,
            MouseTracking::Motion => MouseMode::Motion,
        },
        sgr_mouse: modes.mouse_encoding() == MouseEncoding::Sgr,
        focus_events: modes.dec(DecMode::FocusEvents),
    }
}

/// The wire's cursor shape for the engine's; unset means the client draws its configured style.
#[must_use]
pub(crate) fn shape_of(shape: witty_vt::CursorShape) -> CursorShape {
    match shape {
        witty_vt::CursorShape::Unset => CursorShape::Unset,
        witty_vt::CursorShape::Block => CursorShape::Block,
        witty_vt::CursorShape::Underline => CursorShape::Underline,
        witty_vt::CursorShape::Bar => CursorShape::Beam,
    }
}
