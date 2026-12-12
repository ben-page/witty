//! A single-line text field's model (pure, tested): the text, its cap in bytes, and the keys that edit it.
//! The scrollback search bar is built on it; the Overview's search box follows.

use egui::{Event, Key};

use crate::key_units::KeyUnit;

/// One line of text with a byte cap. Typed and pasted text enter through [`LineField::insert`]; Backspace removes
/// one `char`. No `Ui`: the owner draws it.
#[derive(Clone, Debug, Default)]
pub(crate) struct LineField {
    text: String,
    cap: usize,
}

impl LineField {
    /// An empty field holding at most `cap` bytes.
    pub(crate) const fn new(cap: usize) -> Self {
        Self {
            text: String::new(),
            cap,
        }
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the Overview's search box takes it (plan 18, Task 13)"
        )
    )]
    /// A field holding `text` (cut as [`LineField::insert`] cuts it), at most `cap` bytes.
    pub(crate) fn with_text(cap: usize, text: &str) -> Self {
        let mut field = Self::new(cap);
        field.insert(text);
        field
    }

    /// The text.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Reads one unit of input. A bare `Text` or `Paste` inserts; a key press's text inserts unless the press is
    /// a chord (Ctrl, Alt or Cmd); Backspace with no chord removes one `char`. True when the text changed.
    pub(crate) fn key(&mut self, unit: &KeyUnit<'_>) -> bool {
        match unit.event {
            Event::Text(text) | Event::Paste(text) => self.insert(text),
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                if modifiers.ctrl || modifiers.alt || modifiers.mac_cmd {
                    return false;
                }
                if *key == Key::Backspace {
                    return self.text.pop().is_some();
                }
                unit.text.is_some_and(|text| self.insert(text))
            }
            _ => false,
        }
    }

    /// Appends `text` without its control characters, stopping before the first character that would not fit
    /// whole. True when the text changed.
    pub(crate) fn insert(&mut self, text: &str) -> bool {
        let before = self.text.len();
        for c in text.chars().filter(|c| !c.is_control()) {
            if self.text.len() + c.len_utf8() > self.cap {
                break;
            }
            self.text.push(c);
        }
        self.text.len() != before
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the Overview's search box takes it (plan 18, Task 13)"
        )
    )]
    /// Empties the field. True when it held text.
    pub(crate) fn clear(&mut self) -> bool {
        let had = !self.text.is_empty();
        self.text.clear();
        had
    }
}

#[cfg(test)]
mod tests {
    use egui::Modifiers;

    use super::*;
    use crate::test_events::{press_with, text};

    fn typed(f: &mut LineField, ev: &Event, t: &str) -> bool {
        f.key(&KeyUnit {
            text: Some(t),
            ..KeyUnit::lone(ev)
        })
    }

    #[test]
    fn text_and_paste_enter_by_one_path() {
        let mut f = LineField::new(64);
        assert!(f.key(&KeyUnit::lone(&text("ab"))));
        // A paste with newlines and a NUL: the control characters go, the rest stays.
        assert!(f.key(&KeyUnit::lone(&Event::Paste("c\nd\0e\r\nf\t".into()))));
        assert_eq!(f.text(), "abcdef");
        assert!(typed(&mut f, &press_with(Key::G, Modifiers::NONE), "g"));
        assert!(f.insert("h"));
        assert_eq!(f.text(), "abcdefgh");
        assert!(!f.insert("\n\0"), "only control characters: unchanged");
        // The same cut for both paths.
        let mut a = LineField::new(3);
        let mut b = LineField::new(3);
        a.key(&KeyUnit::lone(&text("a\nbcd")));
        b.key(&KeyUnit::lone(&Event::Paste("a\nbcd".into())));
        assert_eq!((a.text(), b.text()), ("abc", "abc"));
        assert_eq!(LineField::with_text(3, "x\ny").text(), "xy");
        assert!(f.clear());
        assert!(!f.clear());
    }

    #[test]
    fn a_chord_types_nothing() {
        let mut f = LineField::new(64);
        for mods in [
            Modifiers::ALT,
            Modifiers::CTRL,
            Modifiers::MAC_CMD,
            Modifiers::ALT | Modifiers::SHIFT,
        ] {
            assert!(!typed(&mut f, &press_with(Key::R, mods), "r"), "{mods:?}");
        }
        assert_eq!(f.text(), "");
        // The press's own text was dropped; a later bare Text is typed.
        assert!(!typed(&mut f, &press_with(Key::R, Modifiers::ALT), "r"));
        assert!(f.key(&KeyUnit::lone(&text("s"))));
        assert_eq!(f.text(), "s");
        // A chord Backspace deletes nothing; a bare one deletes one char.
        assert!(!f.key(&KeyUnit::lone(&press_with(Key::Backspace, Modifiers::CTRL))));
        assert_eq!(f.text(), "s");
        assert!(f.key(&KeyUnit::lone(&press_with(Key::Backspace, Modifiers::NONE))));
        // Backspace on an empty field changes nothing.
        assert!(!f.key(&KeyUnit::lone(&press_with(Key::Backspace, Modifiers::NONE))));
        // A key that is no edit changes nothing; a press with text types it.
        assert!(!f.key(&KeyUnit::lone(&press_with(Key::ArrowUp, Modifiers::NONE))));
        assert!(typed(&mut f, &press_with(Key::A, Modifiers::SHIFT), "A"));
        assert_eq!(f.text(), "A");
    }

    #[test]
    fn the_cap_never_splits_a_character() {
        // A four-byte character at the cap's edge.
        let mut f = LineField::new(5);
        assert!(f.insert("a😀"));
        assert_eq!((f.text(), f.text().len()), ("a😀", 5));
        assert!(!f.insert("b"));
        let mut f = LineField::new(4);
        assert!(
            f.insert("ab😀c"),
            "stops before the first that does not fit"
        );
        assert_eq!(
            f.text(),
            "ab",
            "the character is not cut, and nothing after it fits in"
        );
        let mut f = LineField::new(3);
        assert!(!f.insert("😀"));
        assert_eq!(f.text(), "");
        // A combining mark is its own char: Backspace removes it alone.
        let mut f = LineField::with_text(8, "e\u{301}");
        assert_eq!(f.text().len(), 3);
        assert!(f.key(&KeyUnit::lone(&press_with(Key::Backspace, Modifiers::NONE))));
        assert_eq!(f.text(), "e");
        // The cap counts the mark's bytes.
        let mut f = LineField::new(2);
        f.insert("e\u{301}");
        assert_eq!(f.text(), "e");
    }
}
