//! [`InputModes`]: a copy of the state the input encoders read.

use super::{
    KeyEvent, MouseEvent, encode_focus, encode_key, encode_mouse, encode_paste, encode_paste_raw,
    encode_text,
};
use crate::grid::ScreenKind;
use crate::state::{DecMode, KittyFlags, Modes};

/// The state that decides what host input sends to the program, copied out of a
/// [`Terminal`](crate::Terminal) by [`Terminal::input_modes`](crate::Terminal::input_modes).
///
/// It encodes exactly as the terminal did when the copy was made, so a host can encode input without reaching the
/// terminal. `InputModes::default()` is a fresh terminal's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InputModes {
    modes: Modes,
    /// The active screen's flags; empty when the kitty keyboard feature is off.
    kitty: KittyFlags,
    /// The active screen, which decides alternate scroll.
    screen: ScreenKind,
}

impl InputModes {
    pub(crate) fn new(modes: Modes, kitty: KittyFlags, screen: ScreenKind) -> Self {
        Self {
            modes,
            kitty,
            screen,
        }
    }

    /// Whether the program asked for pastes to be bracketed.
    #[must_use]
    pub fn bracketed_paste(&self) -> bool {
        self.modes.dec(DecMode::BracketedPaste)
    }

    /// Appends the bytes `event` sends to the program.
    pub fn encode_key(&self, event: &KeyEvent, out: &mut Vec<u8>) {
        encode_key(&self.modes, self.kitty, event, out);
    }

    /// Appends the bytes pasting `text` sends, bracketed when the program asked.
    pub fn encode_paste(&self, text: &str, out: &mut Vec<u8>) {
        encode_paste(&self.modes, text, out);
    }

    /// Appends the bytes Paste Raw sends: every byte of `text` kept, controls included, bracketed when the program
    /// asked, with any paste marker removed.
    pub fn encode_paste_raw(&self, text: &str, out: &mut Vec<u8>) {
        encode_paste_raw(&self.modes, text, out);
    }

    /// Appends the bytes a focus change sends, when the program asked to hear of it.
    pub fn encode_focus(&self, focused: bool, out: &mut Vec<u8>) {
        encode_focus(&self.modes, focused, out);
    }

    /// Appends the bytes a mouse event sends, when the program asked to hear of it.
    pub fn encode_mouse(&self, event: &MouseEvent, out: &mut Vec<u8>) {
        encode_mouse(&self.modes, self.screen, event, out);
    }

    /// Appends the bytes committing `text` with no key sends (an IME commit).
    pub fn encode_text(&self, text: &str, out: &mut Vec<u8>) {
        encode_text(self.kitty, text, out);
    }
}
