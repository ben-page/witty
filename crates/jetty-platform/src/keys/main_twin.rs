//! The main key that stands where a keypad key's twin is on a US keyboard: the number row's digits, the navigation
//! cluster, and a few punctuation keys. A tap records its presses next to the keypad's own, so a client can tell
//! two held twins apart.

use super::KeypadKey;

/// The keypad key whose twin the evdev key code `evdev` is on a US keyboard, whatever the layout types there; `None`
/// for a code that is no twin. No main key stands for `Add`, `Multiply` or `Begin`.
pub(crate) fn main_twin(evdev: u32) -> Option<KeypadKey> {
    Some(match evdev {
        2 => KeypadKey::Kp1,
        3 => KeypadKey::Kp2,
        4 => KeypadKey::Kp3,
        5 => KeypadKey::Kp4,
        6 => KeypadKey::Kp5,
        7 => KeypadKey::Kp6,
        8 => KeypadKey::Kp7,
        9 => KeypadKey::Kp8,
        10 => KeypadKey::Kp9,
        11 => KeypadKey::Kp0,
        12 => KeypadKey::Subtract,
        13 => KeypadKey::Equal,
        28 => KeypadKey::Enter,
        51 => KeypadKey::Separator,
        52 => KeypadKey::Decimal,
        53 => KeypadKey::Divide,
        102 => KeypadKey::Home,
        103 => KeypadKey::Up,
        104 => KeypadKey::PageUp,
        105 => KeypadKey::Left,
        106 => KeypadKey::Right,
        107 => KeypadKey::End,
        108 => KeypadKey::Down,
        109 => KeypadKey::PageDown,
        110 => KeypadKey::Insert,
        111 => KeypadKey::Delete,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn no_two_codes_share_a_twin() {
        let mut seen = HashSet::new();
        for code in 0..=u32::from(u16::MAX) {
            if let Some(key) = main_twin(code) {
                assert!(seen.insert(key), "{key:?} has two main keys (code {code})");
            }
        }
    }

    #[test]
    fn each_keypad_key_but_add_multiply_and_begin_has_a_twin() {
        let twins: HashSet<_> = (0..=u32::from(u16::MAX)).filter_map(main_twin).collect();
        for key in KeypadKey::ALL {
            let has = twins.contains(&key);
            let none = matches!(key, KeypadKey::Add | KeypadKey::Multiply | KeypadKey::Begin);
            assert_eq!(has, !none, "{key:?}");
        }
    }

    #[test]
    fn the_number_row_and_the_cluster_name_their_twins() {
        assert_eq!(main_twin(5), Some(KeypadKey::Kp4));
        assert_eq!(main_twin(11), Some(KeypadKey::Kp0));
        assert_eq!(main_twin(102), Some(KeypadKey::Home));
        assert_eq!(main_twin(111), Some(KeypadKey::Delete));
        assert_eq!(main_twin(30), None, "the A key");
        assert_eq!(main_twin(1), None, "Escape");
    }
}
