//! Which chords one key press fires: the rule the shortcut matcher and every
//! clash check share, so a chord the matcher cannot tell apart is never
//! bound twice.

use super::Chord;

impl Chord {
    /// Whether a press of the key named `key` (a name [`parse_chord`] accepts)
    /// with Shift held as `shift` fires this chord, Ctrl and Alt aside.
    ///
    /// A `plus` chord fires on `plus` whatever the Shift state (some layouts
    /// need Shift for it, others and the keypad do not), and on `equals` (plus
    /// unshifted on a US layout) when it has no Shift or Shift is held. Any
    /// other chord fires on its own key with its own Shift state.
    ///
    /// [`parse_chord`]: super::parse_chord
    #[must_use]
    pub fn fires_on(&self, key: &str, shift: bool) -> bool {
        if self.key == "plus" {
            match key {
                "plus" => true,
                "equals" => !self.shift || shift,
                _ => false,
            }
        } else {
            self.key == key && self.shift == shift
        }
    }

    /// Whether one key press fires both chords: the same Ctrl and Alt, and a
    /// key and Shift state ([`fires_on`](Self::fires_on)) that fire each. Two
    /// such chords cannot both be bound.
    #[must_use]
    pub fn same_press(&self, other: &Chord) -> bool {
        self.ctrl == other.ctrl
            && self.alt == other.alt
            && [self.key.as_str(), other.key.as_str()]
                .into_iter()
                .any(|key| {
                    [false, true]
                        .into_iter()
                        .any(|shift| self.fires_on(key, shift) && other.fires_on(key, shift))
                })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::schema::keys::{Action, bindings, parse_chord};
    use crate::schema::settings::{KeyOverrides, Settings, parse};
    use crate::{ChordCheck, ShortcutOwner, check_chord};

    fn chord(text: &str) -> crate::Chord {
        parse_chord(text).unwrap()
    }

    #[test]
    fn same_press_is_one_key_press() {
        let same = [
            ("ctrl+plus", "ctrl+equals"),
            ("ctrl+plus", "ctrl+shift+equals"),
            ("ctrl+plus", "ctrl+shift+plus"),
            ("ctrl+shift+plus", "ctrl+shift+equals"),
            ("ctrl+t", "ctrl+t"),
            ("ctrl+shift+plus", "ctrl+shift+plus"),
        ];
        let apart = [
            ("ctrl+shift+plus", "ctrl+equals"),
            ("alt+plus", "ctrl+plus"),
            ("ctrl+equals", "ctrl+shift+equals"),
            ("ctrl+1", "ctrl+shift+1"),
        ];
        for (a, b) in same {
            assert!(chord(a).same_press(&chord(b)), "{a} / {b}");
            assert!(chord(b).same_press(&chord(a)), "{b} / {a}");
        }
        for (a, b) in apart {
            assert!(!chord(a).same_press(&chord(b)), "{a} / {b}");
            assert!(!chord(b).same_press(&chord(a)), "{b} / {a}");
        }
    }

    #[test]
    fn the_loader_refuses_plus_and_equals_together() {
        let keys = KeyOverrides(
            [("find".to_owned(), "ctrl+equals".to_owned())]
                .into_iter()
                .collect(),
        );
        let err = bindings(&keys).unwrap_err().to_string();
        assert_eq!(
            err,
            "key binding: find and font_bigger are bound to the same chord"
        );

        let d = Settings::default();
        let l = parse(
            Path::new("config.toml"),
            "[keys]\nfind = \"ctrl+equals\"\n",
            &d,
        );
        assert_eq!(l.errors.len(), 1, "{:?}", l.errors);
        assert_eq!(
            l.errors[0].to_string(),
            "config.toml:2:8: find and font_bigger are bound to the same chord"
        );
        assert_eq!(l.settings.keys, d.keys, "[keys] keeps its defaults");

        let text = "[[profiles]]\nname = \"P\"\nshortcut = \"ctrl+equals\"\n";
        let loaded = parse(Path::new("/c/config.toml"), text, &Settings::default());
        assert!(
            loaded.errors.iter().any(|e| e
                .message()
                .is_some_and(|m| m.contains("shortcut clashes with the font_bigger action"))),
            "{:?}",
            loaded.errors
        );

        assert_eq!(
            check_chord(
                &Settings::default(),
                ShortcutOwner::Action(Action::Find),
                &chord("ctrl+equals")
            ),
            ChordCheck::Taken(ShortcutOwner::Action(Action::FontBigger))
        );

        // Adversarial: on its own, the `equals` chord is fine.
        let alone = KeyOverrides(
            [
                ("font_bigger".to_owned(), "ctrl+equals".to_owned()),
                ("find".to_owned(), "ctrl+alt+f".to_owned()),
            ]
            .into_iter()
            .collect(),
        );
        assert!(bindings(&alone).is_ok());
    }
}
