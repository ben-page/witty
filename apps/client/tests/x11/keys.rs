//! The desk's keyboard: XTEST key events by keysym, as whole chords (the raising test's), typed text, or keys held
//! down and let go one by one (the keypad test's, with the X server's autorepeat off and the sandbox's folder).

use std::path::Path;

use anyhow::{Result, anyhow};
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{
    AutoRepeatMode, ChangeKeyboardControlAux, ConnectionExt as _, KEY_PRESS_EVENT,
    KEY_RELEASE_EVENT,
};
use x11rb::protocol::xtest::ConnectionExt as _;

use super::X11Desk;
use crate::sandbox::{KEYSYM_ALT_L, KEYSYM_CONTROL_L, KEYSYM_SHIFT_L, keysym};

/// Chords and text: what the raising test types.
impl X11Desk {
    /// Presses and releases `chord` (witty-config's: modifiers and a key name) with XTEST.
    pub fn press(&self, chord: &witty_config::Chord) -> Result<()> {
        let mut mods = Vec::new();
        if chord.ctrl {
            mods.push(self.keycode(KEYSYM_CONTROL_L)?);
        }
        if chord.shift {
            mods.push(self.keycode(KEYSYM_SHIFT_L)?);
        }
        if chord.alt {
            mods.push(self.keycode(KEYSYM_ALT_L)?);
        }
        let key = self.keycode(keysym(&chord.key)?)?;
        for &m in &mods {
            self.fake(KEY_PRESS_EVENT, m, 0, 0)?;
        }
        self.fake(KEY_PRESS_EVENT, key, 0, 0)?;
        self.fake(KEY_RELEASE_EVENT, key, 0, 0)?;
        for &m in mods.iter().rev() {
            self.fake(KEY_RELEASE_EVENT, m, 0, 0)?;
        }
        Ok(())
    }

    /// Types `text` (lowercase letters and digits) with XTEST.
    pub fn type_text(&self, text: &str) -> Result<()> {
        for c in text.chars() {
            self.press(&witty_config::parse_chord(&c.to_string())?)?;
        }
        Ok(())
    }

    /// One XTEST event, then a round trip so the server has handled it.
    pub(super) fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<()> {
        self.conn
            .xtest_fake_input(kind, detail, 0, self.root, x, y, 0)?
            .check()?;
        self.conn.get_input_focus()?.reply()?;
        Ok(())
    }

    /// The keycode that types `sym` with no modifier, else any keycode bound to it.
    fn keycode(&self, sym: u32) -> Result<u8> {
        let setup = self.conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = self
            .conn
            .get_keyboard_mapping(min, max - min + 1)?
            .reply()?;
        let per = usize::from(map.keysyms_per_keycode);
        let rows: Vec<&[u32]> = map.keysyms.chunks(per).collect();
        let found = rows
            .iter()
            .position(|r| r.first() == Some(&sym))
            .or_else(|| rows.iter().position(|r| r.contains(&sym)))
            .ok_or_else(|| anyhow!("no keycode types keysym {sym:#x}"))?;
        Ok(min + u8::try_from(found)?)
    }
}

/// What the keypad test drives the desk with: keys held down and let go one by one, by keysym, and the folder its
/// script and output go in.
#[allow(
    dead_code,
    reason = "the keypad test's; the raising test types whole chords"
)]
impl X11Desk {
    /// Presses the key that types keysym `sym` with XTEST and leaves it down.
    pub fn key_down(&self, sym: u32) -> Result<()> {
        self.fake(KEY_PRESS_EVENT, self.keycode(sym)?, 0, 0)
    }

    /// Releases the key that types keysym `sym` with XTEST.
    pub fn key_up(&self, sym: u32) -> Result<()> {
        self.fake(KEY_RELEASE_EVENT, self.keycode(sym)?, 0, 0)
    }

    /// Turns the X server's autorepeat off, so a key held across a slow frame sends no repeats.
    pub fn no_autorepeat(&self) -> Result<()> {
        self.conn
            .change_keyboard_control(
                &ChangeKeyboardControlAux::new().auto_repeat_mode(AutoRepeatMode::OFF),
            )?
            .check()?;
        Ok(())
    }

    /// The sandbox's folder, which the desk's windows can read and write.
    pub fn dir(&self) -> &Path {
        self.sandbox.path()
    }
}
