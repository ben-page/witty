//! The menu chords: which top menu a chord opens, and the letters they use.

use crate::schema::keys::{Action, Chord, parse_chord};
use crate::schema::settings::{ChordModifier, KeyOverrides, MenuSettings};

/// A top menu and the letter that opens it as a menu chord.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TopMenuLetter {
    /// The menu as the file and the code spell it.
    pub name: &'static str,
    /// The menu's title in the menu bar.
    pub title: &'static str,
    /// The letter, lowercase.
    pub letter: char,
}

/// The top menus and their letters, in menu-bar order.
pub const TOP_MENU_LETTERS: [TopMenuLetter; 6] = [
    TopMenuLetter {
        name: "file",
        title: "File",
        letter: 'f',
    },
    TopMenuLetter {
        name: "edit",
        title: "Edit",
        letter: 'e',
    },
    TopMenuLetter {
        name: "pane",
        title: "Pane",
        letter: 'p',
    },
    TopMenuLetter {
        name: "tab",
        title: "Tab",
        letter: 't',
    },
    TopMenuLetter {
        name: "workspace",
        title: "Workspace",
        letter: 'w',
    },
    TopMenuLetter {
        name: "help",
        title: "Help",
        letter: 'h',
    },
];

/// Letters no top menu may take: Ctrl+C, Ctrl+D and Ctrl+Z always reach the
/// program.
pub const REFUSED_TOP_LETTERS: [char; 3] = ['c', 'd', 'z'];

/// The top menu `chord` opens as a menu chord: Ctrl alone or Alt alone (no
/// Shift), that modifier among `menus.chord_modifiers`, and a top menu's
/// letter as the key.
#[must_use]
pub fn menu_chord_menu(chord: &Chord, menus: &MenuSettings) -> Option<&'static TopMenuLetter> {
    if chord.shift || chord.ctrl == chord.alt {
        return None;
    }
    let modifier = if chord.ctrl {
        ChordModifier::Ctrl
    } else {
        ChordModifier::Alt
    };
    if !menus.has_chord_modifier(modifier) {
        return None;
    }
    let mut chars = chord.key.chars();
    let (Some(letter), None) = (chars.next(), chars.next()) else {
        return None;
    };
    TOP_MENU_LETTERS.iter().find(|t| t.letter == letter)
}

/// The problem for `text` (a chord as the file spells it) when it is a menu
/// chord: it opens a top menu.
pub(crate) fn menu_clash_for(text: &str, menus: &MenuSettings) -> Option<String> {
    let chord = parse_chord(text).ok()?;
    let menu = menu_chord_menu(&chord, menus)?;
    let modifier = if chord.ctrl { "ctrl" } else { "alt" };
    Some(format!(
        "{text} opens the {} menu (a menu chord); bind another chord, or take {modifier} out of [menus] chord_modifiers",
        menu.title
    ))
}

/// Every `[keys]` override whose chord is a menu chord: (the action's name as
/// the file spells it, the problem).
pub(crate) fn menu_clashes(
    overrides: &KeyOverrides,
    menus: &MenuSettings,
) -> Vec<(String, String)> {
    overrides
        .0
        .iter()
        .filter(|(name, _)| name.parse::<Action>().is_ok())
        .filter_map(|(name, text)| Some((name.clone(), menu_clash_for(text, menus)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::keys::default_bindings;

    #[test]
    fn menu_chord_menu_reads_modifier_key_and_settings() {
        let both = MenuSettings::default();
        let only = |m| MenuSettings {
            chord_modifiers: vec![m],
            ..MenuSettings::default()
        };
        let title = |c: &str, m: &MenuSettings| {
            menu_chord_menu(&parse_chord(c).unwrap(), m).map(|t| t.title)
        };
        assert_eq!(title("alt+t", &both), Some("Tab"));
        assert_eq!(title("ctrl+w", &both), Some("Workspace"));
        assert_eq!(title("alt+t", &only(ChordModifier::Ctrl)), None);
        assert_eq!(title("ctrl+t", &only(ChordModifier::Alt)), None);
        for off in [
            "alt+shift+t",
            "ctrl+alt+t",
            "ctrl+shift+t",
            "alt+x",
            "alt+c",
            "t",
        ] {
            assert_eq!(title(off, &both), None, "{off}");
        }
    }

    #[test]
    fn default_bindings_open_no_menu() {
        let menus = crate::schema::MenuSettings::default();
        for (chord, action) in default_bindings() {
            assert!(
                menu_chord_menu(&chord, &menus).is_none(),
                "{} opens a menu",
                action.name()
            );
        }
    }
}
