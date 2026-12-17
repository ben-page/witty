//! The Help menu's content as plain data: the shortcut list and the About
//! lines. Pure: the dialogs that show them live in `app::help`.

use witty_protocol::PROTO_VERSION;

use crate::chords::chord_keys;
use crate::command::{CommandId, FIXED_KEYS, FixedKeys, WindowFacts};

/// The user guides' address (opened in the browser).
pub const USER_GUIDES_URL: &str = "https://github.com/ben-page/witty/blob/main/docs/user/README.md";

/// Witty's home, shown in the About dialog.
pub const REPOSITORY_URL: &str = "https://github.com/ben-page/witty";

/// The keys of one shortcut row: a chord drawn as one box per key, or a
/// sentence of fixed keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShortcutKeys {
    /// The keys in order, each drawn in a box.
    Chord(Vec<String>),
    /// A sentence of fixed keys, drawn as wrapped text.
    Prose(String),
}

/// Every shortcut as (what, keys) for the window `facts` describes: the
/// commands that have a bound action and that the window offers, in
/// [`Action::ALL`](witty_config::Action::ALL) order; then the profiles' shortcuts ("New Tab: name");
/// then each mode's fixed keys (`FIXED_KEYS`), `alt_tap` being the `[menus]
/// alt_tap` setting.
#[must_use]
pub fn shortcut_rows(facts: &WindowFacts<'_>, alt_tap: bool) -> Vec<(String, ShortcutKeys)> {
    let mut rows: Vec<(String, ShortcutKeys)> = CommandId::ALL
        .iter()
        .map(|id| id.spec())
        .filter(|spec| (spec.available)(facts))
        .filter_map(|spec| {
            let (chord, _) = facts.bindings.iter().find(|(_, b)| *b == spec.action)?;
            Some((spec.name.to_owned(), ShortcutKeys::Chord(chord_keys(chord))))
        })
        .collect();
    for (i, p) in facts.profiles.iter().enumerate() {
        if let Some((chord, _)) = facts.profile_bindings.iter().find(|(_, j)| *j == i) {
            rows.push((
                format!("New Tab: {}", p.name),
                ShortcutKeys::Chord(chord_keys(chord)),
            ));
        }
    }
    rows.extend(
        FIXED_KEYS
            .iter()
            .filter(|row| (row.shown)(facts, alt_tap))
            .map(|row| {
                let keys = match row.keys {
                    FixedKeys::Chord(keys) => {
                        ShortcutKeys::Chord(keys.iter().map(|k| (*k).to_owned()).collect())
                    }
                    FixedKeys::Prose(text) => ShortcutKeys::Prose(text.to_owned()),
                    FixedKeys::Built(build) => ShortcutKeys::Prose(build(facts)),
                };
                (row.what.to_owned(), keys)
            }),
    );
    rows
}

/// The About dialog's lines: the client version, the protocol version and
/// the license.
#[must_use]
pub fn about_lines() -> [String; 3] {
    [
        format!("Witty {}", env!("CARGO_PKG_VERSION")),
        format!("Protocol {PROTO_VERSION}"),
        "MIT OR Apache-2.0".to_owned(),
    ]
}

#[cfg(test)]
mod tests {
    use witty_config::{Action, KeyOverrides, Profile, WindowMode, bindings, parse_chord};

    use super::ShortcutKeys::{Chord, Prose};
    use super::*;

    /// A window offering every command, with these bindings.
    fn facts<'a>(
        bindings: &'a [(witty_config::Chord, Action)],
        profiles: &'a [witty_config::Profile],
        profile_bindings: &'a [(witty_config::Chord, usize)],
    ) -> WindowFacts<'a> {
        WindowFacts {
            bindings,
            profiles,
            profile_bindings,
            ..WindowFacts::empty()
        }
    }

    #[test]
    fn shortcut_rows_follow_bindings_and_profiles() {
        let mut keys = KeyOverrides::default();
        keys.0
            .insert("new_tab".to_owned(), "ctrl+shift+k".to_owned());
        keys.0
            .insert("menu_mode".to_owned(), "ctrl+shift+space".to_owned());
        let mut bound = bindings(&keys).unwrap();
        bound.retain(|(_, a)| *a != Action::ClosePane);
        let mut htop = Profile::default();
        htop.name = "Htop".to_owned();
        let profiles = [Profile::default(), htop];
        let pb = [(parse_chord("ctrl+alt+h").unwrap(), 1)];
        let rows = shortcut_rows(&facts(&bound, &profiles, &pb), true);
        let find = |what: &str| rows.iter().find(|(w, _)| w == what).map(|(_, k)| k);
        assert_eq!(
            find("New Tab"),
            Some(&Chord(vec!["Ctrl".into(), "Shift".into(), "K".into()]))
        );
        assert_eq!(find("Close Pane"), None);
        assert_eq!(
            find("New Tab: Htop"),
            Some(&Chord(vec!["Ctrl".into(), "Alt".into(), "H".into()]))
        );
        assert_eq!(find("New Tab: "), None, "profile 0 has no shortcut");
        assert_eq!(
            find("Menu Mode"),
            Some(&Chord(vec!["Ctrl".into(), "Shift".into(), "Space".into()]))
        );
        assert_eq!(
            find("Menu mode (Alt tap)"),
            Some(&Chord(vec!["Alt".into()]))
        );
        assert!(find("Resize mode").is_some());
    }

    #[test]
    fn an_unbound_default_shows_no_shortcut() {
        let mut keys = KeyOverrides::default();
        keys.0.insert("new_tab".to_owned(), "None".to_owned());
        let bound = bindings(&keys).unwrap();
        let rows = shortcut_rows(&facts(&bound, &[], &[]), true);
        assert!(rows.iter().all(|(w, _)| w != "New Tab"), "{rows:?}");
        assert!(rows.iter().any(|(w, _)| w == "New Window"));
    }

    #[test]
    fn search_bar_keys_are_listed() {
        let bound = bindings(&KeyOverrides::default()).unwrap();
        let rows = shortcut_rows(&facts(&bound, &[], &[]), true);
        let find = |what: &str| rows.iter().find(|(w, _)| w == what).map(|(_, k)| k);
        assert_eq!(
            find("Find"),
            Some(&Chord(vec!["Ctrl".into(), "Shift".into(), "F".into()]))
        );
        assert_eq!(find("Find Next"), Some(&Chord(vec!["Enter".into()])));
        assert_eq!(
            find("Find Previous"),
            Some(&Chord(vec!["Shift".into(), "Enter".into()]))
        );
        assert!(
            matches!(find("Search bar"), Some(Prose(k)) if k.contains("Alt+R") && k.contains("Esc"))
        );
    }

    #[test]
    fn select_mode_keys_are_listed() {
        let mut keys = KeyOverrides::default();
        keys.0.insert("copy".to_owned(), "ctrl+alt+c".to_owned());
        let bound = bindings(&keys).unwrap();
        let rows = shortcut_rows(&facts(&bound, &[], &[]), true);
        let find = |what: &str| rows.iter().find(|(w, _)| w == what).map(|(_, k)| k);
        assert_eq!(
            find("Select Mode"),
            Some(&Chord(vec!["Ctrl".into(), "Shift".into(), "M".into()]))
        );
        let Some(Prose(keys)) = find("In Select Mode") else {
            panic!("the mode's keys are prose");
        };
        for k in [
            "Arrows",
            "Ctrl+Left/Right",
            "PgUp/PgDn",
            "Home/End",
            "Shift",
            "Enter or Ctrl+Alt+C",
            "Esc or Ctrl+Shift+M",
        ] {
            assert!(keys.contains(k), "{k:?} in {keys:?}");
        }
    }

    #[test]
    fn alt_tap_row_is_absent_when_the_tap_is_off() {
        let mut keys = KeyOverrides::default();
        keys.0
            .insert("menu_mode".to_owned(), "ctrl+shift+space".to_owned());
        let bound = bindings(&keys).unwrap();
        let rows = shortcut_rows(&facts(&bound, &[], &[]), false);
        assert!(rows.iter().all(|(w, _)| !w.contains("Alt tap")));
        assert!(rows.iter().any(|(w, _)| w == "Menu Mode"));
    }

    #[test]
    fn the_menu_chord_row_follows_chord_modifiers() {
        use crate::menus::mode::ChordKeys;
        let bound = bindings(&KeyOverrides::default()).unwrap();
        let rows = |ctrl, alt| {
            let f = WindowFacts {
                chords: ChordKeys { ctrl, alt },
                ..facts(&bound, &[], &[])
            };
            shortcut_rows(&f, true)
        };
        let at =
            |rows: &[(String, ShortcutKeys)], what: &str| rows.iter().position(|(w, _)| w == what);
        for (ctrl, alt, text) in [
            (
                true,
                true,
                "Ctrl or Alt plus a menu's letter opens it; then the entry's letter",
            ),
            (
                true,
                false,
                "Ctrl plus a menu's letter opens it; then the entry's letter",
            ),
            (
                false,
                true,
                "Alt plus a menu's letter opens it; then the entry's letter",
            ),
        ] {
            let rows = rows(ctrl, alt);
            let chords = at(&rows, "Menu chords");
            assert_eq!(
                chords.map(|i| &rows[i].1),
                Some(&Prose(text.to_owned())),
                "{ctrl} {alt}"
            );
            assert_eq!(
                chords.map(|i| i + 1),
                at(&rows, "Menu mode (Alt tap)"),
                "the first of the fixed keys"
            );
        }
        assert_eq!(
            at(&rows(false, false), "Menu chords"),
            None,
            "no chord modifier"
        );
    }

    #[test]
    fn the_overview_s_keys_are_listed() {
        let bound = bindings(&KeyOverrides::default()).unwrap();
        let text = |mode| {
            let f = WindowFacts {
                window_mode: mode,
                ..facts(&bound, &[], &[])
            };
            let rows = shortcut_rows(&f, true);
            match rows.into_iter().find(|(w, _)| w == "In the Overview") {
                Some((_, Prose(t))) => t,
                other => panic!("the Overview's row: {other:?}"),
            }
        };
        let window = text(WindowMode::Window);
        for k in [
            "Up/Down",
            "Enter opens",
            "Shift+Enter opens it in a new window",
            "Delete closes",
            "Ctrl+Enter/Menu",
            "Ctrl+F",
            "Esc",
        ] {
            assert!(window.contains(k), "{k:?} in {window:?}");
        }
        let single = text(WindowMode::Single);
        assert!(!single.contains("Shift+Enter"), "{single:?}");
        assert!(single.contains("Enter opens"), "{single:?}");
    }

    #[test]
    fn about_names_the_version() {
        let [version, proto, license] = about_lines();
        assert!(version.starts_with("Witty 0."), "{version}");
        assert_eq!(version, format!("Witty {}", env!("CARGO_PKG_VERSION")));
        assert_eq!(proto, format!("Protocol {PROTO_VERSION}"));
        assert_eq!(license, "MIT OR Apache-2.0");
    }
}
