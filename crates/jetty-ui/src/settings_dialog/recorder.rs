//! Reading a key press as the chord a shortcut row records: the key named as
//! the file names it, the way the shortcut matcher would fire on it.

use egui::{Key, Modifiers};
use jetty_config::Chord;

use crate::shortcuts::{digit_by_position, key_name};

/// What a press means to a recording shortcut row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RecordPress {
    /// The chord to give the row.
    Chord(Chord),
    /// Plain Escape: stop recording, nothing changes.
    Cancel,
    /// Plain Backspace: the row gets no chord.
    Clear,
    /// A key no chord can name (`?`): nothing to record.
    Unnamed,
}

/// The press of `key` (`physical`: the key's place, as egui reports it) with
/// `mods` held, read as a chord.
///
/// A digit is read by its place (for a character key only: End on the 1's place is `end`), as the matcher
/// matches a digit chord, so
/// Ctrl+Shift+1 records `ctrl+shift+1` whatever the layout prints there
/// (`!` on US, `&` on AZERTY); every other key by the key the layout types.
/// Ctrl is `mods.ctrl`; egui's `command` and the Mac Command key are not
/// read. Plain Escape cancels and plain Backspace clears; with a modifier
/// each is a chord like any other.
pub(crate) fn read_press(key: Key, physical: Option<Key>, mods: Modifiers) -> RecordPress {
    let plain = !(mods.ctrl || mods.alt || mods.shift);
    match key {
        Key::Escape if plain => return RecordPress::Cancel,
        Key::Backspace if plain => return RecordPress::Clear,
        _ => {}
    }
    let digit = digit_by_position(key, physical);
    let Some(name) = digit.or_else(|| key_name(key)) else {
        return RecordPress::Unnamed;
    };
    let mut chord = Chord::default();
    chord.ctrl = mods.ctrl;
    chord.alt = mods.alt;
    chord.shift = mods.shift;
    name.clone_into(&mut chord.key);
    RecordPress::Chord(chord)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetty_config::parse_chord;

    fn mods(ctrl: bool, alt: bool, shift: bool) -> Modifiers {
        Modifiers {
            ctrl,
            alt,
            shift,
            command: ctrl,
            mac_cmd: false,
        }
    }

    fn chord(s: &str) -> RecordPress {
        RecordPress::Chord(parse_chord(s).unwrap())
    }

    #[test]
    fn read_press_names_keys_as_the_file_does() {
        let none = Modifiers::NONE;
        let cases = [
            (Key::T, None, mods(true, false, true), chord("ctrl+shift+t")),
            // Shifted digits: by place, as the matcher fires on them.
            (
                Key::Exclamationmark,
                Some(Key::Num1),
                mods(true, false, true),
                chord("ctrl+shift+1"),
            ),
            // AZERTY's 6 key types `-`.
            (
                Key::Minus,
                Some(Key::Num6),
                mods(true, true, false),
                chord("ctrl+alt+6"),
            ),
            // A non-digit place does not override the key typed.
            (
                Key::Minus,
                Some(Key::Equals),
                mods(true, true, false),
                chord("ctrl+alt+minus"),
            ),
            // The `=` key is `equals`, literally.
            (
                Key::Equals,
                Some(Key::Equals),
                mods(true, false, false),
                chord("ctrl+equals"),
            ),
            // A navigation key on a digit's place is that key, not the digit.
            (
                Key::End,
                Some(Key::Num1),
                mods(true, false, true),
                chord("ctrl+shift+end"),
            ),
            (
                Key::ArrowLeft,
                Some(Key::Num4),
                mods(true, true, false),
                chord("ctrl+alt+left"),
            ),
            (Key::F5, None, none, chord("f5")),
            (Key::Escape, None, none, RecordPress::Cancel),
            (Key::Backspace, None, none, RecordPress::Clear),
            (
                Key::Escape,
                None,
                mods(false, false, true),
                chord("shift+escape"),
            ),
            (
                Key::Backspace,
                None,
                mods(true, false, false),
                chord("ctrl+backspace"),
            ),
            (
                Key::Questionmark,
                None,
                mods(true, false, false),
                RecordPress::Unnamed,
            ),
            // egui's `command` (Ctrl on Linux) is not a second Ctrl.
            (
                Key::K,
                None,
                Modifiers {
                    ctrl: true,
                    command: true,
                    ..Modifiers::NONE
                },
                chord("ctrl+k"),
            ),
            // The Mac Command key alone is no modifier a chord names.
            (
                Key::K,
                None,
                Modifiers {
                    mac_cmd: true,
                    command: true,
                    ..Modifiers::NONE
                },
                chord("k"),
            ),
        ];
        for (key, physical, m, want) in cases {
            assert_eq!(
                read_press(key, physical, m),
                want,
                "{key:?} {physical:?} {m:?}"
            );
        }
    }
}
