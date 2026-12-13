//! The keys no action binds: each mode's fixed keys, as data beside the
//! table. Help lists them; the Overview's list is also what a test feeds
//! its key handler, so a listed key the handler ignores fails there.

use jetty_config::Action;

use super::WindowFacts;
use super::rules::opens;
use crate::chords::chord_text;
use crate::menus::mode::ChordKeys;

/// What a fixed-keys row shows.
#[derive(Clone, Copy, Debug)]
pub enum FixedKeys {
    /// The keys in order, each drawn in a box.
    Chord(&'static [&'static str]),
    /// A sentence of fixed keys.
    Prose(&'static str),
    /// A sentence built from the window's facts (the chords it names).
    Built(fn(&WindowFacts<'_>) -> String),
}

/// One row of a mode's fixed keys.
#[derive(Clone, Copy, Debug)]
pub struct FixedKeyRow {
    /// What the keys do or where they work ("Resize mode").
    pub what: &'static str,
    /// The keys.
    pub keys: FixedKeys,
    /// Whether the row is listed in this window; the flag is the
    /// `[menus] alt_tap` setting.
    pub shown: fn(&WindowFacts<'_>, bool) -> bool,
}

fn always(_: &WindowFacts<'_>, _: bool) -> bool {
    true
}

fn when_alt_tap(_: &WindowFacts<'_>, alt_tap: bool) -> bool {
    alt_tap
}

fn when_chords(facts: &WindowFacts<'_>, _: bool) -> bool {
    facts.chords != ChordKeys::NONE
}

/// The fixed keys of the menu chords, menu mode (the Alt tap), resize mode,
/// the search bar, select mode and the Overview, in the order Help lists
/// them, after the table's chords and the profiles'. The chord that enters
/// menu mode, opens the search bar, turns select mode on or opens the
/// Overview is a row of the table.
pub const FIXED_KEYS: [FixedKeyRow; 8] = [
    FixedKeyRow {
        what: "Menu chords",
        keys: FixedKeys::Built(menu_chord_keys),
        shown: when_chords,
    },
    FixedKeyRow {
        what: "Menu mode (Alt tap)",
        keys: FixedKeys::Chord(&["Alt"]),
        shown: when_alt_tap,
    },
    FixedKeyRow {
        what: "Resize mode",
        keys: FixedKeys::Prose(
            "Arrows move the pane's edge, Shift+Arrows move it further, Enter or Esc finishes",
        ),
        shown: always,
    },
    FixedKeyRow {
        what: "Find Next",
        keys: FixedKeys::Chord(&["Enter"]),
        shown: always,
    },
    FixedKeyRow {
        what: "Find Previous",
        keys: FixedKeys::Chord(&["Shift", "Enter"]),
        shown: always,
    },
    FixedKeyRow {
        what: "Search bar",
        keys: FixedKeys::Prose("Type to search, Alt+R turns regex on or off, Esc closes"),
        shown: always,
    },
    FixedKeyRow {
        what: "In Select Mode",
        keys: FixedKeys::Built(select_mode_keys),
        shown: always,
    },
    FixedKeyRow {
        what: "In the Overview",
        keys: FixedKeys::Built(overview_keys),
        shown: always,
    },
];

/// The menu chords: the chord modifiers `[menus] chord_modifiers` sets.
fn menu_chord_keys(facts: &WindowFacts<'_>) -> String {
    let modifiers = match (facts.chords.ctrl, facts.chords.alt) {
        (true, true) => "Ctrl or Alt",
        (true, false) => "Ctrl",
        (false, true) => "Alt",
        // No chord modifier: `when_chords` does not list the row.
        (false, false) => return String::new(),
    };
    format!("{modifiers} plus a menu's letter opens it; then the entry's letter")
}

/// Select mode's keys; the copy and select mode chords act in the mode too.
fn select_mode_keys(facts: &WindowFacts<'_>) -> String {
    let mut keys = String::from(
        "Arrows move, Ctrl+Left/Right move by word, PgUp/PgDn a page, Home/End the row's ends; \
         Shift extends; Enter",
    );
    for (action, then) in [
        (Action::Copy, " copies; Esc"),
        (Action::SelectMode, " exits"),
    ] {
        if let Some((chord, _)) = facts.bindings.iter().find(|(_, a)| *a == action) {
            keys.push_str(" or ");
            keys.push_str(&chord_text(chord));
        }
        keys.push_str(then);
    }
    keys
}

/// One key of the Overview: what it does, in the Overview's list.
#[derive(Clone, Copy, Debug)]
pub struct OverviewKey {
    /// The keys that do it, as written ("Shift+Enter", "Menu").
    pub keys: &'static [&'static str],
    /// What they do, after the keys ("opens").
    pub does: &'static str,
    /// Whether the window offers it (single window mode has no new window).
    pub shown: fn(&WindowFacts<'_>) -> bool,
}

fn any_window(_: &WindowFacts<'_>) -> bool {
    true
}

/// The keys the Overview's key handler (`overview/keys.rs`) acts on: the
/// list's keys, plus Ctrl+F, Ctrl+Tab and Esc; the keys in its preview are
/// the terminal's.
pub const OVERVIEW_KEYS: [OverviewKey; 11] = [
    OverviewKey {
        keys: &["Up", "Down"],
        does: "move",
        shown: any_window,
    },
    OverviewKey {
        keys: &["PgUp", "PgDn"],
        does: "move a page",
        shown: any_window,
    },
    OverviewKey {
        keys: &["Home", "End"],
        does: "go to the first or last row",
        shown: any_window,
    },
    OverviewKey {
        keys: &["Left", "Right"],
        does: "fold or open a section",
        shown: any_window,
    },
    OverviewKey {
        keys: &["Enter"],
        does: "opens the row's terminal or workspace",
        shown: any_window,
    },
    OverviewKey {
        keys: &["Shift+Enter"],
        does: "opens it in a new window",
        shown: opens,
    },
    OverviewKey {
        keys: &["Delete"],
        does: "closes the row's terminal",
        shown: any_window,
    },
    OverviewKey {
        keys: &["Ctrl+Enter", "Menu"],
        does: "open the row menu",
        shown: any_window,
    },
    OverviewKey {
        keys: &["Ctrl+F"],
        does: "goes to the search",
        shown: any_window,
    },
    OverviewKey {
        keys: &["Ctrl+Tab"],
        does: "cycles the focus",
        shown: any_window,
    },
    OverviewKey {
        keys: &["Esc"],
        does: "clears the search, else closes",
        shown: any_window,
    },
];

/// The Overview's row: each key it handles that this window offers.
fn overview_keys(facts: &WindowFacts<'_>) -> String {
    OVERVIEW_KEYS
        .iter()
        .filter(|k| (k.shown)(facts))
        .map(|k| format!("{} {}", k.keys.join("/"), k.does))
        .collect::<Vec<_>>()
        .join("; ")
}
