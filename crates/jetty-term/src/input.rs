//! Host input encoded by the engine: the bytes a program receives for a key, text, paste, focus change or mouse
//! event.

use jetty_protocol::{KeyEvent, MouseEvent};
use jetty_vt::DecMode;

use crate::term::TermState;
use crate::wire;

/// A copy of what encoding input needs from a terminal: it encodes as the terminal did when the copy was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputModes {
    engine: jetty_vt::InputModes,
    bracketed_paste: bool,
}

impl InputModes {
    /// Whether the program asked for pastes to be bracketed.
    #[must_use]
    pub fn bracketed_paste(&self) -> bool {
        self.bracketed_paste
    }

    /// Appends the bytes `event` sends to the program: nothing when the engine reports nothing for it, or when
    /// the wire names a key it does not have.
    pub fn encode_key(&self, event: &KeyEvent, out: &mut Vec<u8>) {
        if let Some(event) = wire::key_event(event) {
            self.engine.encode_key(&event, out);
        }
    }

    /// Appends the bytes committing `text` with no key sends (an IME commit or a compose result).
    pub fn encode_text(&self, text: &str, out: &mut Vec<u8>) {
        self.engine.encode_text(text, out);
    }

    /// Appends the bytes pasting `text` sends, bracketed when the program asked.
    pub fn encode_paste(&self, text: &str, out: &mut Vec<u8>) {
        self.engine.encode_paste(text, out);
    }

    /// Appends the bytes Paste Raw sends: every byte of `text` kept, controls included, bracketed when the program
    /// asked, with any paste marker removed.
    pub fn encode_paste_raw(&self, text: &str, out: &mut Vec<u8>) {
        self.engine.encode_paste_raw(text, out);
    }

    /// Appends the bytes a focus change sends, when the program asked to hear of it.
    pub fn encode_focus(&self, focused: bool, out: &mut Vec<u8>) {
        self.engine.encode_focus(focused, out);
    }

    /// Appends the bytes a mouse event sends, when the program asked to hear of it.
    pub fn encode_mouse(&self, event: &MouseEvent, out: &mut Vec<u8>) {
        if let Some(event) = wire::mouse_event(*event) {
            self.engine.encode_mouse(&event, out);
        }
    }
}

impl TermState {
    /// A copy of what encoding input needs: it encodes as this terminal does now, whatever the terminal is fed later.
    #[must_use]
    pub fn input_modes(&self) -> InputModes {
        InputModes {
            engine: self.term.input_modes(),
            bracketed_paste: self.term.modes().dec(DecMode::BracketedPaste),
        }
    }

    /// [`InputModes::encode_key`] with the modes the program has set now.
    pub fn encode_key(&self, event: &KeyEvent, out: &mut Vec<u8>) {
        self.input_modes().encode_key(event, out);
    }

    /// [`InputModes::encode_text`] with the modes the program has set now.
    pub fn encode_text(&self, text: &str, out: &mut Vec<u8>) {
        self.input_modes().encode_text(text, out);
    }

    /// [`InputModes::encode_paste`] with the modes the program has set now.
    pub fn encode_paste(&self, text: &str, out: &mut Vec<u8>) {
        self.input_modes().encode_paste(text, out);
    }

    /// [`InputModes::encode_paste_raw`] with the modes the program has set now.
    pub fn encode_paste_raw(&self, text: &str, out: &mut Vec<u8>) {
        self.input_modes().encode_paste_raw(text, out);
    }

    /// [`InputModes::encode_focus`] with the modes the program has set now.
    pub fn encode_focus(&self, focused: bool, out: &mut Vec<u8>) {
        self.input_modes().encode_focus(focused, out);
    }

    /// [`InputModes::encode_mouse`] with the modes the program has set now.
    pub fn encode_mouse(&self, event: &MouseEvent, out: &mut Vec<u8>) {
        self.input_modes().encode_mouse(event, out);
    }
}
