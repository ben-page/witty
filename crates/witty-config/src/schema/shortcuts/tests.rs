use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use super::*;
use crate::schema::keys::{
    bindings, check_bindable, chord_spelling, default_bindings, parse_chord,
};
use crate::schema::menu_chords::{TOP_MENU_LETTERS, menu_chord_menu};
use crate::schema::profiles::profile_bindings;
use crate::schema::settings::{ChordModifier, Loaded, MenuSettings, Settings, parse};

/// A `config.toml` the tests write: `[menus] chord_modifiers`, the `[keys]`
/// lines and the profiles with their shortcuts.
#[derive(Clone)]
struct Fixture {
    chord_modifiers: Option<Vec<&'static str>>,
    keys: BTreeMap<String, String>,
    profiles: Vec<(&'static str, Option<String>)>,
}

impl Fixture {
    /// `[keys] paste_raw = "ctrl+alt+v"`, the profiles `Shell` (no shortcut)
    /// and `Notes` (`ctrl+shift+k`), the default `[menus]`.
    fn base() -> Self {
        Self {
            chord_modifiers: None,
            keys: BTreeMap::from([("paste_raw".to_owned(), "ctrl+alt+v".to_owned())]),
            profiles: vec![("Shell", None), ("Notes", Some("ctrl+shift+k".to_owned()))],
        }
    }

    fn text(&self) -> String {
        let mut t = String::new();
        if let Some(m) = &self.chord_modifiers {
            writeln!(t, "[menus]\nchord_modifiers = {m:?}\n").unwrap();
        }
        if !self.keys.is_empty() {
            t += "[keys]\n";
            for (action, chord) in &self.keys {
                writeln!(t, "{action} = {chord:?}").unwrap();
            }
            t += "\n";
        }
        for (name, shortcut) in &self.profiles {
            writeln!(t, "[[profiles]]\nname = {name:?}").unwrap();
            if let Some(s) = shortcut {
                writeln!(t, "shortcut = {s:?}").unwrap();
            }
            t += "\n";
        }
        t
    }

    /// What the loader makes of the file.
    fn load(&self) -> Loaded {
        parse(
            Path::new("/c/config.toml"),
            &self.text(),
            &Settings::default(),
        )
    }

    /// The file's settings, which must load clean.
    fn settings(&self) -> Settings {
        let loaded = self.load();
        assert!(
            loaded.errors.is_empty(),
            "the fixture loads with errors: {:?}",
            loaded.errors
        );
        loaded.settings
    }

    /// The same file with `owner` given `chord`.
    fn with(mut self, owner: ShortcutOwner, chord: &Chord) -> Self {
        let text = chord_spelling(chord);
        match owner {
            ShortcutOwner::Action(a) => {
                self.keys.insert(a.name().to_owned(), text);
            }
            ShortcutOwner::Profile(i) => self.profiles[i].1 = Some(text),
        }
        self
    }

    /// The same file with `owner` giving its chord up: an action `"none"`,
    /// a profile's `shortcut` line removed.
    fn without(mut self, owner: ShortcutOwner) -> Self {
        match owner {
            ShortcutOwner::Action(a) => {
                self.keys.insert(a.name().to_owned(), "none".to_owned());
            }
            ShortcutOwner::Profile(i) => self.profiles[i].1 = None,
        }
        self
    }
}

fn chord(text: &str) -> Chord {
    parse_chord(text).unwrap()
}

/// Whether one of `loaded`'s errors says `message`.
fn says(loaded: &Loaded, message: &str) -> bool {
    loaded.errors.iter().any(|e| e.message() == Some(message))
}

/// The loader's whole message for `owner`'s line in `f` given `c`, refused
/// for the reason `reason`: a chord no binding can be is the line's binding
/// problem (`key binding: <the line>: <reason>`); any other refusal is a
/// menu chord, said bare for an action and after its name for a profile.
fn loader_message(f: &Fixture, owner: ShortcutOwner, c: &Chord, reason: &str) -> String {
    let text = chord_spelling(c);
    let bindable = check_bindable(c, "").is_ok();
    match owner {
        ShortcutOwner::Action(_) if bindable => reason.to_owned(),
        ShortcutOwner::Action(a) => format!("key binding: {} = {text:?}: {reason}", a.name()),
        ShortcutOwner::Profile(i) => {
            let name = f.profiles[i].0;
            if bindable {
                format!("profile {name:?}: {reason}")
            } else {
                format!("key binding: profile {name:?} shortcut = {text:?}: {reason}")
            }
        }
    }
}

#[test]
fn chord_spelling_round_trips_through_parse_chord() {
    let extra = ["ctrl+alt+shift+f5", "alt+plus", "shift+pageup", "f12"].map(chord);
    for c in default_bindings().into_iter().map(|(c, _)| c).chain(extra) {
        assert_eq!(parse_chord(&chord_spelling(&c)).unwrap(), c, "{c:?}");
    }
    assert_eq!(chord_spelling(&chord("Shift+CTRL+t")), "ctrl+shift+t");
    assert_eq!(chord_spelling(&chord("alt+shift+right")), "alt+shift+right");
    assert_eq!(
        chord_spelling(&chord("shift+alt+ctrl+f5")),
        "ctrl+alt+shift+f5"
    );
}

#[test]
fn check_chord_agrees_with_the_loader() {
    let base = Fixture::base();
    let s = base.settings();
    let owners: Vec<ShortcutOwner> = Action::ALL
        .iter()
        .map(|a| ShortcutOwner::Action(*a))
        .chain([ShortcutOwner::Profile(0), ShortcutOwner::Profile(1)])
        .collect();
    let extra = [
        "ctrl+alt+v",
        "ctrl+shift+k",
        "ctrl+shift+1",
        "ctrl+shift+2",
        "alt+t",
        "alt+x",
        "ctrl+t",
        "a",
        "shift+a",
        "f5",
        "shift+pageup",
    ]
    .map(chord);
    let chords: Vec<Chord> = default_bindings()
        .into_iter()
        .map(|(c, _)| c)
        .chain(extra)
        .collect();
    let (mut free, mut by_action, mut by_profile, mut refused) = (0, 0, 0, 0);
    for &owner in &owners {
        for c in &chords {
            let what = format!("{owner:?} given {}", chord_spelling(c));
            let written = base.clone().with(owner, c).load();
            match check_chord(&s, owner, c) {
                ChordCheck::Free => {
                    assert!(written.errors.is_empty(), "{what}: {:?}", written.errors);
                    free += 1;
                }
                ChordCheck::Taken(other) => {
                    assert_ne!(other, owner, "{what}");
                    assert!(!written.errors.is_empty(), "{what}: taken by {other:?}");
                    let freed = base.clone().without(other).with(owner, c).load();
                    assert!(
                        freed.errors.is_empty(),
                        "{what}, {other:?} without it: {:?}",
                        freed.errors
                    );
                    match other {
                        ShortcutOwner::Action(_) => by_action += 1,
                        ShortcutOwner::Profile(_) => by_profile += 1,
                    }
                }
                ChordCheck::Refused(m) => {
                    let full = loader_message(&base, owner, c, &m);
                    assert!(
                        says(&written, &full),
                        "{what}: {full:?} in {:?}",
                        written.errors
                    );
                    let cleared = owners
                        .iter()
                        .filter(|o| **o != owner)
                        .fold(base.clone(), |f, o| f.without(*o))
                        .with(owner, c)
                        .load();
                    assert!(says(&cleared, &full), "{what}, the rest cleared: {full:?}");
                    refused += 1;
                }
            }
        }
    }
    // Each answer was given, so none of the arms above is vacuous.
    assert!(
        free > 0 && by_action > 0 && by_profile > 0 && refused > 0,
        "free {free}, taken by an action {by_action}, by a profile {by_profile}, refused {refused}"
    );
}

#[test]
fn a_profile_past_the_list_is_checked_as_a_new_one() {
    let s = Fixture::base().settings();
    let new = ShortcutOwner::Profile(2);
    assert_eq!(
        check_chord(&s, new, &chord("ctrl+shift+k")),
        ChordCheck::Taken(ShortcutOwner::Profile(1))
    );
    assert_eq!(
        check_chord(&s, new, &chord("ctrl+alt+v")),
        ChordCheck::Taken(ShortcutOwner::Action(Action::PasteRaw))
    );
    assert_eq!(check_chord(&s, new, &chord("alt+x")), ChordCheck::Free);
    assert!(matches!(
        check_chord(&s, new, &chord("alt+t")),
        ChordCheck::Refused(_)
    ));
}

#[test]
fn an_action_takes_a_profile_s_automatic_chord_freely() {
    let base = Fixture::base();
    let s = base.settings();
    let first = chord("ctrl+shift+1");
    let shell_chord = |s: &Settings| {
        let actions = bindings(&s.keys).unwrap();
        profile_bindings(&s.profiles, &actions)
            .unwrap()
            .into_iter()
            .find(|(_, i)| *i == 0)
            .map(|(c, _)| c)
    };
    assert_eq!(shell_chord(&s), Some(first.clone()));
    let find = ShortcutOwner::Action(Action::Find);
    assert_eq!(check_chord(&s, find, &first), ChordCheck::Free);
    let after = base.with(find, &first).settings();
    assert_eq!(shell_chord(&after), None);
}

#[test]
fn a_ctrl_menu_chord_is_refused_as_reserved() {
    let s = Fixture::base().settings();
    for t in TOP_MENU_LETTERS {
        let text = format!("ctrl+{}", t.letter);
        let c = chord(&text);
        assert!(menu_chord_menu(&c, &s.menus).is_some(), "{text}");
        assert_eq!(
            check_chord(&s, ShortcutOwner::Action(Action::NewTab), &c),
            ChordCheck::Refused("bare ctrl+letter is reserved for the terminal program".to_owned()),
            "{text}"
        );
    }
}

#[test]
fn menu_chord_holders_agree_with_the_loader() {
    let base = Fixture {
        chord_modifiers: Some(vec!["ctrl"]),
        keys: BTreeMap::from([("find".to_owned(), "alt+f".to_owned())]),
        profiles: vec![("Shell", None), ("Notes", Some("alt+w".to_owned()))],
    };
    let s = base.settings();
    let menus = |modifiers: Vec<ChordModifier>| MenuSettings {
        chord_modifiers: modifiers,
        ..MenuSettings::default()
    };
    let holders = menu_chord_holders(&s, &menus(vec![ChordModifier::Ctrl, ChordModifier::Alt]));
    assert_eq!(
        holders,
        vec![
            (chord("alt+f"), ShortcutOwner::Action(Action::Find)),
            (chord("alt+w"), ShortcutOwner::Profile(1)),
        ]
    );
    assert_eq!(
        menu_chord_holders(&s, &menus(vec![ChordModifier::Ctrl])),
        []
    );
    assert_eq!(menu_chord_holders(&s, &menus(Vec::new())), []);

    let ticked = Fixture {
        chord_modifiers: Some(vec!["ctrl", "alt"]),
        ..base
    };
    assert!(!ticked.load().errors.is_empty());
    let cleared = holders
        .iter()
        .fold(ticked, |f, (_, owner)| f.without(*owner));
    assert!(
        cleared.load().errors.is_empty(),
        "{:?}",
        cleared.load().errors
    );
}

#[test]
fn the_default_bindings_hold_no_menu_chord() {
    // The loader's menu-chord rule reads only `[keys]` lines; the holders
    // read every binding, defaults included. They agree while no default is
    // a menu chord.
    let both = MenuSettings {
        chord_modifiers: vec![ChordModifier::Ctrl, ChordModifier::Alt],
        ..MenuSettings::default()
    };
    assert_eq!(menu_chord_holders(&Settings::default(), &both), []);
}
