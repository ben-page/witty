//! The keypad keys a tap has seen pressed and not yet released, by key code.
//!
//! A keypad key's name follows the modifiers at the moment of the event (Num Lock, Shift), so a release can name a
//! different key than its press did. The tracker here remembers the name each press recorded, so the release is
//! recorded under it, and only a recorded press gets one.

use super::KeypadKey;

/// The most keypad keys a [`HeldKeypadKeys`] remembers at once; past it, the oldest is forgotten.
pub const MAX_HELD_KEYPAD_KEYS: usize = 32;

/// The keypad keys pressed and not yet released, each under the key code of its press and the name that press
/// recorded. Pure and fixed in size: it reserves [`MAX_HELD_KEYPAD_KEYS`] once and never grows.
#[derive(Debug, Clone)]
pub struct HeldKeypadKeys {
    /// Oldest press first; at most [`MAX_HELD_KEYPAD_KEYS`].
    held: Vec<(u32, KeypadKey)>,
}

impl Default for HeldKeypadKeys {
    fn default() -> Self {
        Self {
            held: Vec::with_capacity(MAX_HELD_KEYPAD_KEYS),
        }
    }
}

impl HeldKeypadKeys {
    /// Records a press of key code `code` that was named `key`. A code already held is renamed `key`; when
    /// [`MAX_HELD_KEYPAD_KEYS`] codes are held, the oldest is forgotten.
    pub fn press(&mut self, code: u32, key: KeypadKey) {
        if let Some(entry) = self.held.iter_mut().find(|(c, _)| *c == code) {
            entry.1 = key;
            return;
        }
        if self.held.len() == MAX_HELD_KEYPAD_KEYS {
            self.held.remove(0);
        }
        self.held.push((code, key));
    }

    /// Forgets key code `code`, returning the key its press was named; `None` when the code is not held.
    pub fn release(&mut self, code: u32) -> Option<KeypadKey> {
        let i = self.held.iter().position(|(c, _)| *c == code)?;
        Some(self.held.remove(i).1)
    }

    /// Whether any held code was named `key`.
    #[must_use]
    pub fn holds(&self, key: KeypadKey) -> bool {
        self.held.iter().any(|&(_, k)| k == key)
    }

    /// Forgets every code.
    pub fn clear(&mut self) {
        self.held.clear();
    }

    /// The reserved capacity, which never changes: for tests that pin "never allocates".
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.held.capacity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_names_its_press_once() {
        let mut held = HeldKeypadKeys::default();
        held.press(76, KeypadKey::Kp5);
        assert_eq!(held.release(76), Some(KeypadKey::Kp5));
        assert_eq!(held.release(76), None);
    }

    #[test]
    fn a_release_of_a_code_never_pressed_is_none() {
        let mut held = HeldKeypadKeys::default();
        assert_eq!(held.release(76), None);
        held.press(75, KeypadKey::Kp4);
        assert_eq!(held.release(76), None);
    }

    #[test]
    fn a_second_press_renames_the_code() {
        let mut held = HeldKeypadKeys::default();
        held.press(75, KeypadKey::Kp4);
        held.press(75, KeypadKey::Left);
        assert_eq!(held.release(75), Some(KeypadKey::Left));
        assert_eq!(held.release(75), None);
    }

    #[test]
    fn holds_answers_by_key_until_its_last_code_is_released() {
        let mut held = HeldKeypadKeys::default();
        held.press(76, KeypadKey::Kp5);
        held.press(300, KeypadKey::Kp5);
        assert!(held.holds(KeypadKey::Kp5));
        assert!(!held.holds(KeypadKey::Kp4));
        held.release(76);
        assert!(held.holds(KeypadKey::Kp5), "code 300 still holds it");
        held.release(300);
        assert!(!held.holds(KeypadKey::Kp5));
    }

    #[test]
    fn past_the_cap_the_oldest_code_is_forgotten_without_allocating() {
        let mut held = HeldKeypadKeys::default();
        let capacity = held.capacity();
        let last = u32::try_from(MAX_HELD_KEYPAD_KEYS).expect("the cap fits a code");
        for code in 0..=last {
            held.press(code, KeypadKey::Kp1);
        }
        assert_eq!(held.release(0), None, "the oldest was forgotten");
        assert_eq!(
            held.release(last),
            Some(KeypadKey::Kp1),
            "the newest is held"
        );
        assert_eq!(held.capacity(), capacity, "it never grew");
    }

    #[test]
    fn clear_forgets_every_code() {
        let mut held = HeldKeypadKeys::default();
        held.press(75, KeypadKey::Kp4);
        held.press(76, KeypadKey::Kp5);
        held.clear();
        assert!(!held.holds(KeypadKey::Kp4));
        assert_eq!(held.release(75), None);
        assert_eq!(held.release(76), None);
    }
}
