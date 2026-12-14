//! The Shortcuts page's model: the actions grouped by the menu that holds
//! them, the draft of shortcut edits ([`ShortcutDraft`]), and the questions
//! a clash asks. Every clash is the loader's own answer
//! ([`check_chord`], [`menu_chord_holders`]).
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "the Shortcuts page and its rows draw from it")
)]

use std::collections::{BTreeMap, BTreeSet};

use jetty_config::{
    Action, Chord, ChordCheck, MenuSettings, PROFILE_SHORTCUT_KEY, SettingEdit, SettingValue,
    Settings, ShortcutOwner, bindings, check_chord, chord_spelling, default_bindings, key_edit,
    menu_chord_holders, parse_chord, set_action_chord, set_profile_shortcut,
};

use super::draft::Draft;
use crate::chords::{chord_keys, chord_text};
use crate::command::CommandId;
use crate::menus::placed_commands;
use crate::menus::tree::TOP_MENUS;

/// The catalogue key of the menu chord modifiers.
pub(crate) const MENU_CHORD_MODIFIERS: &str = "menus.chord_modifiers";

/// The note on the menu chord modifiers row when a reload undid its change.
pub(crate) const MENU_CHORDS_NOTE: &str =
    "config.toml now has shortcuts that would be menu chords; your change was undone.";

/// The title of the group of actions no bar menu holds.
const OTHER: &str = "Other";

/// The actions under one heading of the Shortcuts page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ShortcutGroup {
    /// The bar menu's title, or `"Other"`.
    pub(crate) title: &'static str,
    /// Its actions, in the menu's order (`"Other"`: [`Action::ALL`] order).
    pub(crate) actions: Vec<Action>,
}

/// The Shortcuts page's groups: one per bar menu, in the bar's order, each
/// with the actions of the commands it places; then `"Other"`, the actions
/// no menu places, in [`Action::ALL`] order. Every action is in one group.
pub(crate) fn action_groups() -> Vec<ShortcutGroup> {
    let mut groups: Vec<ShortcutGroup> = TOP_MENUS
        .iter()
        .map(|m| ShortcutGroup {
            title: m.title,
            actions: placed_commands(m.id)
                .into_iter()
                .map(|id| id.spec().action)
                .collect(),
        })
        .collect();
    let other = Action::ALL
        .iter()
        .copied()
        .filter(|a| !groups.iter().any(|g| g.actions.contains(a)))
        .collect();
    groups.push(ShortcutGroup {
        title: OTHER,
        actions: other,
    });
    groups
}

/// The place of `a` in [`Action::ALL`], which orders the draft's edits.
pub(crate) fn position(a: Action) -> Option<usize> {
    Action::ALL.iter().position(|x| *x == a)
}

/// The chord `s` binds to `a` (`None`: unbound). Settings whose `[keys]`
/// does not resolve read as the defaults, as the clash query reads them.
fn file_chord(s: &Settings, a: Action) -> Option<Chord> {
    bindings(&s.keys)
        .unwrap_or_else(|_| default_bindings())
        .into_iter()
        .find(|(_, x)| *x == a)
        .map(|(c, _)| c)
}

/// The chord `a` has by default (`None`: unbound by default).
pub(crate) fn default_chord(a: Action) -> Option<Chord> {
    file_chord(&Settings::default(), a)
}

/// Shortcut edits over a base `Settings`, none applied until Save: a chord
/// (or none) per changed action, and the profiles made Automatic. Each edit
/// differs from the base; setting the base's own value removes it.
#[derive(Clone, Debug, Default)]
pub(crate) struct ShortcutDraft {
    /// Each changed action's chord (`None`: unbound), by its place in
    /// [`Action::ALL`].
    actions: BTreeMap<usize, Option<Chord>>,
    /// The profiles made Automatic (their own shortcut removed), by name.
    automatic: BTreeSet<String>,
    /// The note on each action row whose change a reload undid, by its
    /// place in [`Action::ALL`]; it clears on the row's next edit.
    notes: BTreeMap<usize, String>,
}

impl ShortcutDraft {
    /// The chord `a` has in the draft over `base` (`None`: unbound).
    pub(crate) fn chord(&self, base: &Settings, a: Action) -> Option<Chord> {
        match position(a).and_then(|i| self.actions.get(&i)) {
            Some(chord) => chord.clone(),
            None => file_chord(base, a),
        }
    }

    /// The chord of every action in the draft over `base`, in
    /// [`Action::ALL`] order: [`chord`](Self::chord) of each, with `base`'s
    /// bindings resolved once.
    pub(crate) fn chords(&self, base: &Settings) -> Vec<Option<Chord>> {
        let file = bindings(&base.keys).unwrap_or_else(|_| default_bindings());
        Action::ALL
            .iter()
            .enumerate()
            .map(|(i, &a)| match self.actions.get(&i) {
                Some(chord) => chord.clone(),
                None => file.iter().find(|(_, x)| *x == a).map(|(c, _)| c.clone()),
            })
            .collect()
    }

    /// Gives `a` the chord `chord` (`None`: unbound). The chord `base`
    /// already binds removes the edit. The row's note clears.
    pub(crate) fn set(&mut self, base: &Settings, a: Action, chord: Option<Chord>) {
        let Some(i) = position(a) else { return };
        self.notes.remove(&i);
        if chord == file_chord(base, a) {
            self.actions.remove(&i);
        } else {
            self.actions.insert(i, chord);
        }
    }

    /// Makes the profile at `profile` in `base` Automatic: its own shortcut
    /// goes, and its place gives it one. A profile with none already needs
    /// no edit.
    pub(crate) fn make_automatic(&mut self, base: &Settings, profile: usize) {
        if let Some(p) = base.profiles.get(profile)
            && p.shortcut.is_some()
        {
            self.automatic.insert(p.name.clone());
        }
    }

    /// Whether the draft changes `a`'s chord from the file's.
    pub(crate) fn is_changed(&self, a: Action) -> bool {
        position(a).is_some_and(|i| self.actions.contains_key(&i))
    }

    /// Whether the draft holds any edit.
    pub(crate) fn is_dirty(&self) -> bool {
        !self.actions.is_empty() || !self.automatic.is_empty()
    }

    /// The note on `a`'s row: why a reload undid its change.
    pub(crate) fn note(&self, a: Action) -> Option<&str> {
        position(a)
            .and_then(|i| self.notes.get(&i))
            .map(String::as_str)
    }

    /// Writes the draft into `s` as the file would load it after Save.
    pub(crate) fn apply(&self, s: &mut Settings) {
        for (&i, chord) in &self.actions {
            if let Some(&a) = Action::ALL.get(i) {
                set_action_chord(&mut s.keys, a, chord.as_ref());
            }
        }
        self.apply_automatic(s);
    }

    /// Writes the Automatic edits into `s`.
    fn apply_automatic(&self, s: &mut Settings) {
        for name in &self.automatic {
            if let Some(i) = s.profiles.iter().position(|p| p.name == *name) {
                set_profile_shortcut(&mut s.profiles, i, None);
            }
        }
    }

    /// The file edits Save writes: the actions in [`Action::ALL`] order
    /// (`[keys]` lines, by the save rule), then each profile of `base` made
    /// Automatic, by name (its `shortcut` line removed).
    pub(crate) fn edits(&self, base: &Settings) -> Vec<SettingEdit> {
        let actions = self
            .actions
            .iter()
            .filter_map(|(&i, chord)| Action::ALL.get(i).map(|&a| key_edit(a, chord.as_ref())));
        let profiles = self
            .automatic
            .iter()
            .filter(|name| base.profiles.iter().any(|p| p.name == **name))
            .map(|name| SettingEdit::in_profile(name, PROFILE_SHORTCUT_KEY, None));
        actions.chain(profiles).collect()
    }

    /// Adopts `base`, a new read of the file: an action edit `base` already
    /// holds goes, and an Automatic edit goes once its profile (by name) is
    /// gone or has no shortcut of its own. Then each kept edit the loader
    /// would refuse against `base` goes, its row noting why: `menus` (the
    /// menus a kept menu chord modifiers edit gives) first, then the
    /// actions in [`Action::ALL`] order. False when `menus` goes.
    ///
    /// Each check is the clash query's on settings that load clean: the
    /// base with the Automatic edits, every changed action unbound, and the
    /// edits already kept. An edit that goes gives its action the base's
    /// chord back, so the checks start again from there.
    pub(super) fn rebase(&mut self, base: &Settings, menus: Option<&MenuSettings>) -> bool {
        self.actions.retain(|&i, chord| {
            Action::ALL
                .get(i)
                .is_some_and(|&a| *chord != file_chord(base, a))
        });
        self.automatic.retain(|name| {
            base.profiles
                .iter()
                .any(|p| p.name == *name && p.shortcut.is_some())
        });
        let mut menus = menus;
        loop {
            let mut kept = base.clone();
            self.apply_automatic(&mut kept);
            for &i in self.actions.keys() {
                if let Some(&a) = Action::ALL.get(i) {
                    set_action_chord(&mut kept.keys, a, None);
                }
            }
            if let Some(m) = menus {
                if menu_chord_holders(&kept, m).is_empty() {
                    kept.menus = m.clone();
                } else {
                    menus = None;
                    continue;
                }
            }
            match self.first_refused(&mut kept) {
                Some((i, note)) => {
                    self.actions.remove(&i);
                    self.notes.insert(i, note);
                }
                None => return menus.is_some(),
            }
        }
    }

    /// The first action edit, in [`Action::ALL`] order, the loader would
    /// refuse on top of `kept`, with its row's note; each edit before it is
    /// written into `kept`.
    fn first_refused(&self, kept: &mut Settings) -> Option<(usize, String)> {
        for (&i, chord) in &self.actions {
            let (Some(&a), Some(chord)) = (Action::ALL.get(i), chord) else {
                // Unbinding never clashes; it is in `kept` already.
                continue;
            };
            let note = match check_chord(kept, ShortcutOwner::Action(a), chord) {
                ChordCheck::Free => {
                    set_action_chord(&mut kept.keys, a, Some(chord));
                    continue;
                }
                ChordCheck::Taken(other) => format!(
                    "config.toml now gives {} to {}; your change was undone.",
                    chord_text(chord),
                    owner_name(other, kept)
                ),
                // A refusal the chord itself did not have before is a menu
                // chord the file's `[menus]` now makes.
                _ => format!(
                    "config.toml now makes {} a menu chord; your change was undone.",
                    chord_text(chord)
                ),
            };
            return Some((i, note));
        }
        None
    }
}

/// Whether the Shortcuts page's filter `query` shows a row named `name`
/// with the chord `chord`, case-insensitively: `query` is part of the name,
/// or it reads as keys of the chord, spelled as the page shows them
/// (`Ctrl+Shift+PgUp`) or as `config.toml` does (`ctrl+shift+pageup`). A
/// row with no chord matches on `shown`, what it shows instead (`None`,
/// `Automatic (none free)`). An empty `query` shows every row.
///
/// Keys of a chord: the query's keys, split at `+`, match a run of the
/// chord's keys, each whole but the last, which may be the start of one
/// (so typing toward a chord never empties the list): `ctrl+sh` and
/// `ctrl+shift+ta` find Ctrl+Shift+Tab. A last key that is already a key
/// name matches only that key, or the start of a modifier: `ctrl+shift+t`
/// finds Ctrl+Shift+T and not Ctrl+Shift+Tab, `ctrl+a` finds Ctrl+Alt+1.
pub(crate) fn filter_matches(query: &str, name: &str, chord: Option<&Chord>, shown: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() || name.to_lowercase().contains(&q) {
        return true;
    }
    let Some(chord) = chord else {
        return shown.to_lowercase().contains(&q);
    };
    let parts: Vec<&str> = q.split('+').map(str::trim).collect();
    let shown: Vec<String> = chord_keys(chord).iter().map(|k| k.to_lowercase()).collect();
    let spelled = chord_spelling(chord);
    let spelled: Vec<&str> = spelled.split('+').collect();
    keys_match(&parts, &shown) || keys_match(&parts, &spelled)
}

/// The modifier keys, as both spellings name them.
const MODIFIERS: [&str; 3] = ["ctrl", "alt", "shift"];

/// Whether the query's keys `parts` match a run of the chord's `keys` (both
/// lowercase), as [`filter_matches`] says.
fn keys_match<K: AsRef<str>>(parts: &[&str], keys: &[K]) -> bool {
    let Some((last, whole)) = parts.split_last() else {
        return false;
    };
    let Some(starts) = keys.len().checked_sub(parts.len()) else {
        return false;
    };
    (0..=starts).any(|i| {
        let run = &keys[i..i + parts.len()];
        whole.iter().zip(run).all(|(p, k)| *p == k.as_ref())
            && run
                .last()
                .is_some_and(|k| last_key_matches(last, k.as_ref()))
    })
}

/// Whether the query's last key `part` matches the chord's key `key`.
fn last_key_matches(part: &str, key: &str) -> bool {
    // A key name as either spelling has it: a modifier, a key `parse_chord`
    // takes, or the page's PgUp and PgDn.
    let complete = MODIFIERS.contains(&part)
        || matches!(part, "pgup" | "pgdn")
        || (!part.is_empty() && parse_chord(part).is_ok());
    if complete {
        part == key || (MODIFIERS.contains(&key) && key.starts_with(part))
    } else {
        key.starts_with(part)
    }
}

/// A question the Shortcuts page asks before a change that takes a chord
/// from its holder.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ShortcutQuestion {
    /// `chord`, wanted by `owner`, is `taken`'s: give it to `owner`, and
    /// leave `taken` without it?
    Replace {
        /// What would get the chord.
        owner: ShortcutOwner,
        /// The chord.
        chord: Chord,
        /// What holds it now.
        taken: ShortcutOwner,
    },
    /// The menu chord modifiers `modifiers` would make `holders`' chords
    /// menu chords: clear them?
    ClearMenuChords {
        /// The `menus.chord_modifiers` value wanted.
        modifiers: SettingValue,
        /// Each chord it would make a menu chord, with its holder.
        holders: Vec<(Chord, ShortcutOwner)>,
    },
}

/// What the page calls `owner` in `s`: the command's palette name, or
/// `New Tab: <profile name>`, as the Help shortcut list does.
pub(crate) fn owner_name(owner: ShortcutOwner, s: &Settings) -> String {
    match owner {
        ShortcutOwner::Action(a) => CommandId::for_action(a)
            .map_or(a.name(), |id| id.spec().name)
            .to_owned(),
        ShortcutOwner::Profile(i) => format!(
            "New Tab: {}",
            s.profiles.get(i).map_or("", |p| p.name.as_str())
        ),
        // Unreachable today: `ShortcutOwner` is `#[non_exhaustive]`, so a
        // match outside `jetty-config` needs this arm.
        other => format!("{other:?}"),
    }
}

/// The words of `q`, its holders named as in `s`.
pub(crate) fn question_text(q: &ShortcutQuestion, s: &Settings) -> String {
    match q {
        ShortcutQuestion::Replace { chord, taken, .. } => format!(
            "{} already does {}. Use it here instead?",
            chord_text(chord),
            owner_name(*taken, s)
        ),
        ShortcutQuestion::ClearMenuChords { holders, .. } => {
            let chords: Vec<String> = holders.iter().map(|(c, _)| chord_text(c)).collect();
            let names: Vec<String> = holders.iter().map(|(_, o)| owner_name(*o, s)).collect();
            let (verb, them) = if holders.len() == 1 {
                ("is", "it")
            } else {
                ("are", "them")
            };
            format!(
                "{} {verb} used by {}. Clear {them}?",
                chords.join(", "),
                names.join(", ")
            )
        }
    }
}

/// The question the menu chord modifiers `wanted` asks first: `Some` when
/// the draft's candidate, with `wanted` as `menus.chord_modifiers`, has
/// shortcuts that would be menu chords.
pub(crate) fn menu_chord_question(
    draft: &Draft,
    wanted: &SettingValue,
) -> Option<ShortcutQuestion> {
    let e = jetty_config::entry(MENU_CHORD_MODIFIERS)?;
    let candidate = draft.candidate();
    let mut with = candidate.clone();
    e.write(&mut with, wanted);
    clear_question(&candidate, &with.menus, wanted)
}

/// Clear, on the menu chord modifiers question: sets the modifiers to
/// `modifiers` and frees every chord they would make a menu chord (an
/// action is left unbound, a profile made Automatic), in one change to the
/// draft, so it never holds a clash. The holders are asked again of the
/// draft as it is now.
pub(crate) fn clear_menu_chords(draft: &mut Draft, modifiers: &SettingValue) {
    let Some(e) = jetty_config::entry(MENU_CHORD_MODIFIERS) else {
        return;
    };
    let holders: Vec<ShortcutOwner> = match menu_chord_question(draft, modifiers) {
        Some(ShortcutQuestion::ClearMenuChords { holders, .. }) => {
            holders.into_iter().map(|(_, owner)| owner).collect()
        }
        _ => Vec::new(),
    };
    draft.set_freeing(e, modifiers.clone(), &holders);
}

/// The clear question for `candidate` under `menus` (`modifiers`, the value
/// asked for): `None` when no shortcut would be a menu chord.
fn clear_question(
    candidate: &Settings,
    menus: &MenuSettings,
    modifiers: &SettingValue,
) -> Option<ShortcutQuestion> {
    let holders = menu_chord_holders(candidate, menus);
    (!holders.is_empty()).then(|| ShortcutQuestion::ClearMenuChords {
        modifiers: modifiers.clone(),
        holders,
    })
}

#[cfg(test)]
mod tests;
