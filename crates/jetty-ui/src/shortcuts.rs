//! Matching key presses against the configured shortcut bindings.

use egui::{Key, Modifiers};
use jetty_config::{Action, Chord};

/// How a press's key is compared with a chord's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyMatch {
    /// A digit chord against the key's position (egui's `physical_key`): Ctrl+Shift+1 is the
    /// key that types 1 on a US layout, whatever this layout prints on it (`!` on US with
    /// Shift, `&` or `-` on AZERTY), as Ghostty and Windows Terminal match digits. Only a
    /// character key counts ([`digit_by_position`]): a navigation key on a digit's place (a
    /// keypad End on the 1) is no digit.
    Physical,
    /// Any chord against the key the layout types (egui's `key`).
    Logical,
}

/// The matching passes, in order: a chord matched by position wins over one matched by the
/// key the layout types.
const KEY_MATCH_ORDER: [KeyMatch; 2] = [KeyMatch::Physical, KeyMatch::Logical];

/// The first of `bindings` this key press fires: digit chords by position first, then every
/// chord by the logical key (see [`chord_matches`]).
pub(crate) fn match_binding<T: Copy>(
    bindings: &[(Chord, T)],
    key: Key,
    physical: Option<Key>,
    mods: Modifiers,
) -> Option<T> {
    KEY_MATCH_ORDER.iter().find_map(|&by| {
        bindings
            .iter()
            .find(|(chord, _)| chord_matches_by(chord, key, physical, mods, by))
            .map(|(_, t)| *t)
    })
}

/// The action bound to this key press, if any.
///
/// Modifiers must match exactly, except for `plus` chords (see
/// `chord_matches`): they match egui's `Plus` key with or without Shift, and
/// its `Equals` key ignoring Shift only when the chord itself has none (so
/// Ctrl+= grows the font, but Alt+= is not Alt+Shift+plus). Ctrl is `mods.ctrl`; on Linux and
/// Windows egui's `command` is the same key, and the Mac Command key is not
/// used for bindings. A digit chord matches the key's position first (`physical`), then the
/// key the layout types; a navigation key on a digit's place (a keypad End) has no digit position.
#[must_use]
pub fn match_action(
    bindings: &[(Chord, Action)],
    key: Key,
    physical: Option<Key>,
    mods: Modifiers,
) -> Option<Action> {
    match_binding(bindings, key, physical, mods)
}

/// Whether this key press fires `chord`, by position (digit chords, for a character key only) or by the
/// logical key.
///
/// A "plus" chord matches the plus key whatever the shift state (it needs
/// shift on some layouts, not on others or the keypad), and the `=` key (plus
/// unshifted on a US layout): ignoring shift there too when the chord has no
/// shift (Ctrl+= is Ctrl+plus), requiring it when the chord does (Alt+= is
/// not Alt+Shift+plus). Every other chord matches its shift state exactly.
pub(crate) fn chord_matches(
    chord: &Chord,
    key: Key,
    physical: Option<Key>,
    mods: Modifiers,
) -> bool {
    KEY_MATCH_ORDER
        .iter()
        .any(|&by| chord_matches_by(chord, key, physical, mods, by))
}

fn chord_matches_by(
    chord: &Chord,
    key: Key,
    physical: Option<Key>,
    mods: Modifiers,
    by: KeyMatch,
) -> bool {
    let key_ok = match by {
        KeyMatch::Physical => {
            digit_by_position(key, physical) == Some(chord.key.as_str())
                && chord.shift == mods.shift
        }
        KeyMatch::Logical if chord.key == "plus" => match key {
            Key::Plus => true,
            Key::Equals => !chord.shift || mods.shift,
            _ => false,
        },
        KeyMatch::Logical => key_name(key) == Some(chord.key.as_str()) && chord.shift == mods.shift,
    };
    key_ok && chord.ctrl == mods.ctrl && chord.alt == mods.alt
}

/// The digit (`"0"` to `"9"`) on the place `physical` names, when `key` is a character key (one that may type text):
/// a keypad End on the 1's place is no 1.
pub(crate) fn digit_by_position(key: Key, physical: Option<Key>) -> Option<&'static str> {
    physical
        .and_then(key_name)
        .filter(|name| is_digit(name) && crate::input::may_type_text(key))
}

/// Whether a chord's key is one of `0` to `9`.
pub(crate) fn is_digit(name: &str) -> bool {
    matches!(name.as_bytes(), [b'0'..=b'9'])
}

/// The config name of a key, for the keys a binding can name (the settings
/// dialog's recorder names a press with it too).
pub(crate) fn key_name(key: Key) -> Option<&'static str> {
    Some(match key {
        Key::A => "a",
        Key::B => "b",
        Key::C => "c",
        Key::D => "d",
        Key::E => "e",
        Key::F => "f",
        Key::G => "g",
        Key::H => "h",
        Key::I => "i",
        Key::J => "j",
        Key::K => "k",
        Key::L => "l",
        Key::M => "m",
        Key::N => "n",
        Key::O => "o",
        Key::P => "p",
        Key::Q => "q",
        Key::R => "r",
        Key::S => "s",
        Key::T => "t",
        Key::U => "u",
        Key::V => "v",
        Key::W => "w",
        Key::X => "x",
        Key::Y => "y",
        Key::Z => "z",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",
        Key::F1 => "f1",
        Key::F2 => "f2",
        Key::F3 => "f3",
        Key::F4 => "f4",
        Key::F5 => "f5",
        Key::F6 => "f6",
        Key::F7 => "f7",
        Key::F8 => "f8",
        Key::F9 => "f9",
        Key::F10 => "f10",
        Key::F11 => "f11",
        Key::F12 => "f12",
        Key::Plus => "plus",
        Key::Equals => "equals",
        Key::Minus => "minus",
        Key::Comma => "comma",
        Key::Tab => "tab",
        Key::PageUp => "pageup",
        Key::PageDown => "pagedown",
        Key::Home => "home",
        Key::End => "end",
        Key::Insert => "insert",
        Key::Delete => "delete",
        Key::ArrowLeft => "left",
        Key::ArrowRight => "right",
        Key::ArrowUp => "up",
        Key::ArrowDown => "down",
        Key::Space => "space",
        Key::Enter => "enter",
        Key::Escape => "escape",
        Key::Backspace => "backspace",
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
