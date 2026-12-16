//! The keys a tap has seen pressed and recorded, and not yet released, by key code.
//!
//! A key's name follows the modifiers at the moment of the event (Num Lock, Shift), so a release can name a
//! different key than its press did. The tracker here remembers the name each press recorded, so the release is
//! recorded under it, and only a recorded press gets one. A press of a code already held is a repeat: it is refused.

use super::RecordedKey;

/// The most codes a [`HeldKeys`] remembers at once; past it, the oldest is forgotten.
pub const MAX_HELD_KEYS: usize = 32;

/// The keys pressed and not yet released, each under the key code of its press and the name that press recorded.
/// Pure and fixed in size: it reserves [`MAX_HELD_KEYS`] once and never grows.
#[derive(Debug, Clone)]
pub struct HeldKeys {
    /// Oldest press first; at most [`MAX_HELD_KEYS`].
    held: Vec<(u32, RecordedKey)>,
}

impl Default for HeldKeys {
    fn default() -> Self {
        Self {
            held: Vec::with_capacity(MAX_HELD_KEYS),
        }
    }
}

impl HeldKeys {
    /// Records a press of key code `code` that was named `key`, and returns `true`. A code already held is a repeat:
    /// it returns `false` and the name it has stays. When [`MAX_HELD_KEYS`] codes are held, the oldest is forgotten.
    pub fn press(&mut self, code: u32, key: RecordedKey) -> bool {
        if self.held.iter().any(|&(c, _)| c == code) {
            return false;
        }
        if self.held.len() == MAX_HELD_KEYS {
            self.held.remove(0);
        }
        self.held.push((code, key));
        true
    }

    /// Forgets key code `code`, returning the key its press was named; `None` when the code is not held.
    pub fn release(&mut self, code: u32) -> Option<RecordedKey> {
        let i = self.held.iter().position(|(c, _)| *c == code)?;
        Some(self.held.remove(i).1)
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
    use crate::keys::KeypadKey;

    fn kp(key: KeypadKey) -> RecordedKey {
        RecordedKey::Keypad(key)
    }

    #[test]
    fn a_release_names_its_press_once() {
        let mut held = HeldKeys::default();
        assert!(held.press(76, kp(KeypadKey::Kp5)));
        assert_eq!(held.release(76), Some(kp(KeypadKey::Kp5)));
        assert_eq!(held.release(76), None);
    }

    #[test]
    fn a_release_of_a_code_never_pressed_is_none() {
        let mut held = HeldKeys::default();
        assert_eq!(held.release(76), None);
        held.press(75, kp(KeypadKey::Kp4));
        assert_eq!(held.release(76), None);
    }

    #[test]
    fn a_second_press_of_a_held_code_is_a_repeat() {
        let mut held = HeldKeys::default();
        assert!(held.press(75, kp(KeypadKey::Kp4)));
        assert!(!held.press(75, kp(KeypadKey::Left)), "a repeat");
        assert_eq!(held.release(75), Some(kp(KeypadKey::Kp4)), "the first name");
        assert_eq!(held.release(75), None);
        assert!(held.press(75, kp(KeypadKey::Left)), "after its release");
    }

    #[test]
    fn past_the_cap_the_oldest_code_is_forgotten_without_allocating() {
        let mut held = HeldKeys::default();
        let capacity = held.capacity();
        let last = u32::try_from(MAX_HELD_KEYS).expect("the cap fits a code");
        for code in 0..=last {
            held.press(code, RecordedKey::MainTwin(KeypadKey::Kp1));
        }
        assert_eq!(held.release(0), None, "the oldest was forgotten");
        assert_eq!(
            held.release(last),
            Some(RecordedKey::MainTwin(KeypadKey::Kp1)),
            "the newest is held"
        );
        assert_eq!(held.capacity(), capacity, "it never grew");
    }

    #[test]
    fn clear_forgets_every_code() {
        let mut held = HeldKeys::default();
        held.press(75, kp(KeypadKey::Kp4));
        held.press(76, kp(KeypadKey::Kp5));
        held.clear();
        assert_eq!(held.release(75), None);
        assert_eq!(held.release(76), None);
    }
}
