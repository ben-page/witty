//! The keypad keysyms, by value: the keypad key a keysym names. A tap resolves a key event to a keysym (through
//! libxkbcommon on Wayland, through XKB's own tables on X11) and names the keypad key here, so neither needs the
//! other's library for the values.

use super::KeypadKey;

// The keysym values (X11's `keysymdef.h`): one block, `0xff8d` to `0xffbd`.
const KP_ENTER: u32 = 0xff8d;
const KP_HOME: u32 = 0xff95;
const KP_LEFT: u32 = 0xff96;
const KP_UP: u32 = 0xff97;
const KP_RIGHT: u32 = 0xff98;
const KP_DOWN: u32 = 0xff99;
/// Also `KP_Page_Up`.
const KP_PRIOR: u32 = 0xff9a;
/// Also `KP_Page_Down`.
const KP_NEXT: u32 = 0xff9b;
const KP_END: u32 = 0xff9c;
const KP_BEGIN: u32 = 0xff9d;
const KP_INSERT: u32 = 0xff9e;
const KP_DELETE: u32 = 0xff9f;
const KP_MULTIPLY: u32 = 0xffaa;
const KP_ADD: u32 = 0xffab;
const KP_SEPARATOR: u32 = 0xffac;
const KP_SUBTRACT: u32 = 0xffad;
const KP_DECIMAL: u32 = 0xffae;
const KP_DIVIDE: u32 = 0xffaf;
const KP_0: u32 = 0xffb0;
const KP_1: u32 = 0xffb1;
const KP_2: u32 = 0xffb2;
const KP_3: u32 = 0xffb3;
const KP_4: u32 = 0xffb4;
const KP_5: u32 = 0xffb5;
const KP_6: u32 = 0xffb6;
const KP_7: u32 = 0xffb7;
const KP_8: u32 = 0xffb8;
const KP_9: u32 = 0xffb9;
const KP_EQUAL: u32 = 0xffbd;

/// The keypad key a keysym names, `None` for any other keysym.
pub(crate) fn keypad_key(keysym: u32) -> Option<KeypadKey> {
    Some(match keysym {
        KP_0 => KeypadKey::Kp0,
        KP_1 => KeypadKey::Kp1,
        KP_2 => KeypadKey::Kp2,
        KP_3 => KeypadKey::Kp3,
        KP_4 => KeypadKey::Kp4,
        KP_5 => KeypadKey::Kp5,
        KP_6 => KeypadKey::Kp6,
        KP_7 => KeypadKey::Kp7,
        KP_8 => KeypadKey::Kp8,
        KP_9 => KeypadKey::Kp9,
        KP_DECIMAL => KeypadKey::Decimal,
        KP_DIVIDE => KeypadKey::Divide,
        KP_MULTIPLY => KeypadKey::Multiply,
        KP_SUBTRACT => KeypadKey::Subtract,
        KP_ADD => KeypadKey::Add,
        KP_ENTER => KeypadKey::Enter,
        KP_EQUAL => KeypadKey::Equal,
        KP_SEPARATOR => KeypadKey::Separator,
        KP_LEFT => KeypadKey::Left,
        KP_RIGHT => KeypadKey::Right,
        KP_UP => KeypadKey::Up,
        KP_DOWN => KeypadKey::Down,
        KP_PRIOR => KeypadKey::PageUp,
        KP_NEXT => KeypadKey::PageDown,
        KP_HOME => KeypadKey::Home,
        KP_END => KeypadKey::End,
        KP_INSERT => KeypadKey::Insert,
        KP_DELETE => KeypadKey::Delete,
        KP_BEGIN => KeypadKey::Begin,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn each_keypad_key_has_one_keysym_in_the_keypad_block() {
        let mut named = HashSet::new();
        for keysym in 0..=0xffff {
            if let Some(key) = keypad_key(keysym) {
                assert!(
                    (0xff8d..=0xffbd).contains(&keysym),
                    "{keysym:#x} is outside the keypad block"
                );
                assert!(named.insert(key), "{key:?} has two keysyms");
            }
        }
        assert_eq!(
            named.len(),
            KeypadKey::ALL.len(),
            "every keypad key has a keysym"
        );
        assert_eq!(keypad_key(0), None, "NoSymbol");
    }

    /// The values against libxkbcommon's own names, which only the Wayland tap links.
    #[cfg(feature = "wayland")]
    #[test]
    fn every_keypad_keysym_names_its_key() {
        use xkbcommon_dl::keysyms as k;
        let table = [
            (k::KP_0, KeypadKey::Kp0),
            (k::KP_1, KeypadKey::Kp1),
            (k::KP_2, KeypadKey::Kp2),
            (k::KP_3, KeypadKey::Kp3),
            (k::KP_4, KeypadKey::Kp4),
            (k::KP_5, KeypadKey::Kp5),
            (k::KP_6, KeypadKey::Kp6),
            (k::KP_7, KeypadKey::Kp7),
            (k::KP_8, KeypadKey::Kp8),
            (k::KP_9, KeypadKey::Kp9),
            (k::KP_Decimal, KeypadKey::Decimal),
            (k::KP_Divide, KeypadKey::Divide),
            (k::KP_Multiply, KeypadKey::Multiply),
            (k::KP_Subtract, KeypadKey::Subtract),
            (k::KP_Add, KeypadKey::Add),
            (k::KP_Enter, KeypadKey::Enter),
            (k::KP_Equal, KeypadKey::Equal),
            (k::KP_Separator, KeypadKey::Separator),
            (k::KP_Left, KeypadKey::Left),
            (k::KP_Right, KeypadKey::Right),
            (k::KP_Up, KeypadKey::Up),
            (k::KP_Down, KeypadKey::Down),
            (k::KP_Prior, KeypadKey::PageUp),
            (k::KP_Page_Up, KeypadKey::PageUp),
            (k::KP_Next, KeypadKey::PageDown),
            (k::KP_Page_Down, KeypadKey::PageDown),
            (k::KP_Home, KeypadKey::Home),
            (k::KP_End, KeypadKey::End),
            (k::KP_Insert, KeypadKey::Insert),
            (k::KP_Delete, KeypadKey::Delete),
            (k::KP_Begin, KeypadKey::Begin),
        ];
        for (sym, key) in table {
            assert_eq!(keypad_key(sym), Some(key), "{sym:#x}");
        }
        let named: HashSet<_> = table.iter().map(|&(_, key)| key).collect();
        assert_eq!(
            named.len(),
            KeypadKey::ALL.len(),
            "every keypad key has a keysym"
        );
        for sym in [
            k::_4,
            k::a,
            k::Return,
            k::Left,
            k::KP_Tab,
            k::KP_Space,
            k::KP_F1,
            0,
        ] {
            assert_eq!(keypad_key(sym), None, "{sym:#x} is not a keypad key");
        }
    }
}
