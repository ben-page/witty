//! The shortcut clash query: what giving a chord to an action or a profile
//! would make of the file ([`check_chord`]), and which shortcuts a `[menus]`
//! value would turn into menu chords ([`menu_chord_holders`]). Every answer
//! comes from the loader's own rules (`keys`, `profiles`, `menu_chords`);
//! this module states none of its own.

use crate::error::ConfigError;
use crate::schema::keys::{self, Action, Chord, chord_spelling};
use crate::schema::menu_chords::{menu_chord_menu, menu_clash_for};
use crate::schema::profiles::{self, Profile};
use crate::schema::settings::{MenuSettings, Settings};

/// What can hold a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ShortcutOwner {
    /// An action, by its `[keys]` binding.
    Action(Action),
    /// A profile, by its place in [`Settings::profiles`], by its own
    /// `shortcut`.
    Profile(usize),
}

/// What the loader would make of a chord given to a [`ShortcutOwner`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChordCheck {
    /// It loads clean.
    Free,
    /// Another owner holds the chord; it loads clean once that owner gives
    /// the chord up.
    Taken(ShortcutOwner),
    /// The chord can never be the owner's: why, in the loader's words for
    /// the line that would be written, without the owner and the chord the
    /// loader names first (`a key that types needs ctrl or alt, …`, `alt+t
    /// opens the Tab menu (a menu chord); …`).
    Refused(String),
}

/// What the loader would make of `s` with `owner` given `chord`, spelled as
/// [`chord_spelling`] writes it.
///
/// [`ChordCheck::Refused`] carries the loader's reason: for an action, its
/// `[keys]` problem or the menu chord it would be; for a profile, its
/// `shortcut` problem or the menu chord it would be. The loader's message
/// names the line first (`key binding: new_tab = "tab": `, `profile
/// "Notes": `); the reason leaves that out. A menu chord's reason is the
/// same bare text for an action and a profile (`alt+t opens the Tab menu
/// …`).
/// [`ChordCheck::Taken`] names the other owner whose own chord it is: an
/// action's binding or a profile's own `shortcut` (a profile's automatic
/// Ctrl+Shift+N gives way, so it is never taken). The owner's own current
/// chord is [`ChordCheck::Free`]. A [`ShortcutOwner::Profile`] past the list
/// is checked as a new, unnamed profile at its end.
///
/// The answer is the loader's only for settings that load clean, as a
/// load's settings always do; for other settings it may not be.
#[must_use]
pub fn check_chord(s: &Settings, owner: ShortcutOwner, chord: &Chord) -> ChordCheck {
    let text = chord_spelling(chord);
    // The menu chord's reason is `menu_clash_for`'s: an action's problem
    // says it bare, a profile's after its name
    // (`profiles::shortcut_menu_clash`).
    let refusal = match owner {
        ShortcutOwner::Action(action) => {
            let line = keys::override_line(action.name(), &text);
            keys::override_chord(action.name(), &text)
                .err()
                .map(|e| reason(&e, &line))
        }
        ShortcutOwner::Profile(i) => {
            let p = s.profiles.get(i).cloned().unwrap_or_else(Profile::default);
            let line = profiles::shortcut_line(&p, &text);
            profiles::shortcut_chord(&p, &text)
                .err()
                .map(|e| reason(&e, &line))
        }
    }
    .or_else(|| menu_clash_for(&text, &s.menus));
    if let Some(message) = refusal {
        return ChordCheck::Refused(message);
    }
    held_chords(s)
        .into_iter()
        .find(|(held, other)| held.same_press(chord) && *other != owner)
        .map_or(ChordCheck::Free, |(_, other)| ChordCheck::Taken(other))
}

/// Why `e`, the loader's binding error for `line`, refuses it: its message
/// without the `<line>: ` it starts with. Any other error keeps its whole
/// text.
fn reason(e: &ConfigError, line: &str) -> String {
    if let ConfigError::Binding(message) = e
        && let Some(why) = message
            .strip_prefix(line)
            .and_then(|rest| rest.strip_prefix(": "))
    {
        return why.to_owned();
    }
    e.to_string()
}

/// Every action binding and every profile's own shortcut in `s` that `menus`
/// would make a menu chord: actions in [`Action::ALL`] order, then profiles
/// in list order.
///
/// The answer is the loader's only for settings that load clean, as a
/// load's settings always do; for other settings it may not be.
#[must_use]
pub fn menu_chord_holders(s: &Settings, menus: &MenuSettings) -> Vec<(Chord, ShortcutOwner)> {
    held_chords(s)
        .into_iter()
        .filter(|(chord, _)| menu_chord_menu(chord, menus).is_some())
        .collect()
}

/// Every chord an owner holds in `s`: each action's binding, in
/// [`Action::ALL`] order, then each profile's own `shortcut`, in list order.
/// A load's settings always resolve (a debug build asserts it); others that
/// do not give the default bindings and no profile shortcut.
fn held_chords(s: &Settings) -> Vec<(Chord, ShortcutOwner)> {
    let bindings = keys::bindings(&s.keys);
    debug_assert!(bindings.is_ok(), "[keys] does not resolve: {bindings:?}");
    let bindings = bindings.unwrap_or_else(|_| keys::default_bindings());
    let actions = Action::ALL.iter().filter_map(|action| {
        let (chord, _) = bindings.iter().find(|(_, a)| a == action)?;
        Some((chord.clone(), ShortcutOwner::Action(*action)))
    });
    let own = profiles::own_profile_bindings(&s.profiles);
    debug_assert!(own.is_ok(), "the profile shortcuts do not resolve: {own:?}");
    let own = own.unwrap_or_default();
    let profiles = own
        .into_iter()
        .map(|(chord, i)| (chord, ShortcutOwner::Profile(i)));
    actions.chain(profiles).collect()
}

#[cfg(test)]
mod tests;
