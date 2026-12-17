//! The recorded keys that are down: each matched press whose release has been neither matched nor given up on, by
//! the platform's key code, with the press egui reported for it.

use egui::Key;
use jetty_platform::{KeypadKey, MAX_HELD_KEYS};

use crate::input::may_type_text;

/// A key press as egui reported it, with the keypad key the press went as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PressedKey {
    /// egui's key.
    pub key: Key,
    /// egui's physical key: one for a main key and its keypad twin, none for the keypad's decimal key.
    pub physical: Option<Key>,
    /// The keypad key, when the press was tagged as one.
    pub keypad: Option<KeypadKey>,
}

impl PressedKey {
    /// Where the key is, as far as egui tells: its physical key, else its key.
    pub(crate) fn place(self) -> Key {
        self.physical.unwrap_or(self.key)
    }

    /// Whether an event of `key` and `physical` comes from this press's place. The keypad's decimal key has no
    /// physical key in egui, and Num Lock renames it, so its two names are one place.
    pub(crate) fn is_at(self, key: Key, physical: Option<Key>) -> bool {
        let decimal = |k| matches!(k, Key::Period | Key::Comma | Key::Delete);
        self.place() == physical.unwrap_or(key)
            || (self.physical.or(physical).is_none() && decimal(self.key) && decimal(key))
    }

    /// Whether a press event of `key` and `physical` can be this press's autorepeat: it is at its place, and no
    /// other key of that place. Keypad 4 with Num Lock off (`ArrowLeft`) has the main 4's place and is not its
    /// repeat, while a held keypad key itself goes from one to the other when Num Lock changes.
    pub(crate) fn repeats_as(self, key: Key, physical: Option<Key>) -> bool {
        self.is_at(key, physical)
            && (self.keypad.is_some() || may_type_text(self.key) == may_type_text(key))
    }

    /// Whether a release event of `key` and `physical` can be this press's. Modifiers may have renamed the key since,
    /// so a physical key decides when egui gave the press one.
    pub(super) fn releases_as(self, key: Key, physical: Option<Key>) -> bool {
        self.physical == physical && self.is_at(key, physical)
    }
}

/// A recorded key that is down.
#[derive(Debug, Clone, Copy)]
struct Down {
    code: u32,
    press: PressedKey,
    /// Its release matched in this frame: no other release can be its own, but the frame's events before that
    /// release still find it down.
    released: bool,
}

/// The recorded keys that are down, oldest first. Fixed in size: it reserves [`MAX_HELD_KEYS`] once; past it, the
/// oldest is forgotten.
#[derive(Debug)]
pub(super) struct DownKeys(Vec<Down>);

impl Default for DownKeys {
    fn default() -> Self {
        Self(Vec::with_capacity(MAX_HELD_KEYS))
    }
}

impl DownKeys {
    /// Starts a frame: the keys released in the last one are up.
    pub(super) fn begin_frame(&mut self) {
        self.0.retain(|d| !d.released);
    }

    /// `code` went down with `press`.
    pub(super) fn press(&mut self, code: u32, press: PressedKey) {
        self.lose(code);
        if self.0.len() == MAX_HELD_KEYS {
            self.0.remove(0);
        }
        self.0.push(Down {
            code,
            press,
            released: false,
        });
    }

    /// `code`'s release matched: it is up from the next frame on.
    pub(super) fn release(&mut self, code: u32) {
        if let Some(d) = self.0.iter_mut().find(|d| d.code == code) {
            d.released = true;
        }
    }

    /// `code` is up as of now.
    pub(super) fn lose(&mut self, code: u32) {
        self.0.retain(|d| d.code != code);
    }

    /// The press of `code`, while no release matched it.
    pub(super) fn unreleased(&self, code: u32) -> Option<PressedKey> {
        self.0
            .iter()
            .find(|d| d.code == code && !d.released)
            .map(|d| d.press)
    }

    /// The presses no release matched, oldest first.
    pub(super) fn presses(&self) -> impl Iterator<Item = PressedKey> + '_ {
        self.0.iter().filter(|d| !d.released).map(|d| d.press)
    }

    /// Whether `code` was down at some time in this frame.
    pub(super) fn is_down(&self, code: u32) -> bool {
        self.0.iter().any(|d| d.code == code)
    }

    /// Whether a key that was down at some time in this frame repeats as a press event of `key` and `physical`.
    pub(super) fn holds(&self, key: Key, physical: Option<Key>) -> bool {
        self.0.iter().any(|d| d.press.repeats_as(key, physical))
    }

    /// Forgets every key.
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// The buffer's capacity, to show a frame allocates nothing.
    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.0.capacity()
    }
}
