//! The dialog's draft of `[[profiles]]` ([`ProfilesDraft`]): the rows of the
//! profile list, each with a stable [`RowId`], the profile as the file last
//! had it (`was`) and as it is now, and what a reload does to them. It owns
//! every profile value, a profile's own shortcut included (a Replace on the
//! Shortcuts page clears it here). Pure; its changes are `pub(super)`, so
//! only [`Draft`](super::draft::Draft) makes them, keeping `default_profile`
//! in step. Also [`shortcut_texts`], what each profile's shortcut shows.
//!
//! The module: `reload`, what a new read of the file does to the rows.

use jetty_config::{
    Chord, Profile, ProfileWrite, SettingEdit, Settings, bindings, default_bindings, parse_chord,
    profile_bindings,
};

use super::list_op::ListOp;
use crate::chords::chord_text;

mod reload;

/// The longest profile name the loader takes, in characters.
const NAME_MAX: usize = 64;

/// The name "+ Add profile" gives, numbered while it is taken.
const NEW_PROFILE: &str = "New profile";

/// What a duplicate's name adds to the original's.
const COPY: &str = " copy";

/// What a profile with no shortcut shows when its place gives it none.
const NONE_FREE: &str = "Automatic (none free)";

/// A profile row's id: stable while the dialog is open, through moves,
/// renames and reloads, and never given to a second row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RowId(u32);

/// A row's id and the profile the file had for it (`None`: added in the
/// dialog, or kept after the file removed it).
#[derive(Clone, Debug)]
struct Row {
    id: RowId,
    was: Option<Profile>,
}

impl Row {
    /// Whether `now` differs from what the file has for the row.
    fn is_edited(&self, now: &Profile) -> bool {
        self.was.as_ref() != Some(now)
    }

    /// The name the file has for the row.
    fn was_name(&self) -> Option<&str> {
        self.was.as_ref().map(|w| w.name.as_str())
    }
}

/// The profile list over a base list: rows in the draft's order. `now` and
/// `rows` are parallel, so the list reads as a slice.
#[derive(Clone, Debug)]
pub(crate) struct ProfilesDraft {
    /// The file's list: what the dots and the dirty check compare with.
    base: Vec<Profile>,
    /// Each row's profile now, in the draft's order.
    now: Vec<Profile>,
    /// Each row's id and `was`, in the same order as `now`.
    rows: Vec<Row>,
    /// The id the next new row gets.
    next_id: u32,
    /// Why the last reload undid edits; they clear on the next reload that
    /// changes something, or the user's next add, duplicate, move or
    /// delete, never on a field's edit, so a key press on a profile's page
    /// never moves the fields under them.
    notes: Vec<String>,
    /// The row each of `notes` is about (`None`: a row that went), in the
    /// same order.
    note_rows: Vec<Option<RowId>>,
}

impl ProfilesDraft {
    /// The draft of `base`, with no edit.
    pub(crate) fn new(base: &[Profile]) -> Self {
        let mut d = Self {
            base: Vec::new(),
            now: Vec::new(),
            rows: Vec::new(),
            next_id: 0,
            notes: Vec::new(),
            note_rows: Vec::new(),
        };
        d.adopt(base.to_vec());
        d
    }

    /// Makes `base` the base and every row its profile, unedited, each
    /// with a new id.
    fn adopt(&mut self, base: Vec<Profile>) {
        self.rows = base
            .iter()
            .map(|p| Row {
                id: self.fresh_id(),
                was: Some(p.clone()),
            })
            .collect();
        self.now.clone_from(&base);
        self.base = base;
    }

    /// An id no row has had.
    fn fresh_id(&mut self) -> RowId {
        let id = RowId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    /// The profiles, in the draft's order.
    pub(crate) fn list(&self) -> &[Profile] {
        &self.now
    }

    /// The id of the row at `i`.
    pub(crate) fn id_at(&self, i: usize) -> Option<RowId> {
        self.rows.get(i).map(|r| r.id)
    }

    /// The place of the row `id`; `None` once it is gone.
    pub(crate) fn index_of(&self, id: RowId) -> Option<usize> {
        self.rows.iter().position(|r| r.id == id)
    }

    /// The profile the file has for the row `id`; `None` for a row added in
    /// the dialog (or kept after the file removed it).
    pub(crate) fn was(&self, id: RowId) -> Option<&Profile> {
        self.rows
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| r.was.as_ref())
    }

    /// Whether the row at `i` shows a dot: the file has a different profile
    /// in its place (the row is new, edited or moved).
    pub(crate) fn is_marked(&self, i: usize) -> bool {
        self.now.get(i).is_some_and(|p| self.base.get(i) != Some(p))
    }

    /// Whether the list differs from the file's.
    pub(crate) fn is_dirty(&self) -> bool {
        self.now != self.base
    }

    /// The edit Save writes: every row, in the draft's order, as the file
    /// had it and as it is now. `None` while the list is the file's.
    pub(crate) fn edit(&self) -> Option<SettingEdit> {
        self.is_dirty().then(|| {
            SettingEdit::profiles(
                self.rows
                    .iter()
                    .zip(&self.now)
                    .map(|(r, p)| ProfileWrite::new(r.was.clone(), p.clone()))
                    .collect(),
            )
        })
    }

    /// Why a reload undid edits, one per profile: `config.toml changed
    /// "<name>"; your changes to it were undone.` when the new file clashes
    /// with the edit, or `<cause>; your changes to "<name>" were undone.` when
    /// the file has an error in `[keys]`, `[[profiles]]` or `[menus]`,
    /// `<cause>` saying which (`LockedBy::profile_note`), or `config.toml
    /// changed [[profiles]]; your changes to "<name>" were undone.` when the
    /// file removed every profile the user kept.
    pub(crate) fn notes(&self) -> &[String] {
        &self.notes
    }

    /// The notes about the row `id`, for its page.
    pub(crate) fn notes_on(&self, id: RowId) -> impl Iterator<Item = &str> {
        self.notes
            .iter()
            .zip(&self.note_rows)
            .filter(move |(_, row)| **row == Some(id))
            .map(|(n, _)| n.as_str())
    }

    /// Forgets the notes.
    pub(in crate::settings_dialog) fn clear_notes(&mut self) {
        self.notes.clear();
        self.note_rows.clear();
    }

    /// Whether the row at `i` differs from what the file has for it (a row
    /// the file does not have always does).
    pub(super) fn is_edited(&self, i: usize) -> bool {
        match (self.rows.get(i), self.now.get(i)) {
            (Some(r), Some(p)) => r.is_edited(p),
            _ => false,
        }
    }

    /// The first edited row.
    pub(super) fn first_edited(&self) -> Option<usize> {
        (0..self.now.len()).find(|&i| self.is_edited(i))
    }

    /// Sets the row `id` to `p`. False, changing nothing, for a row that is
    /// gone or already `p`.
    pub(super) fn set(&mut self, id: RowId, p: Profile) -> bool {
        let Some(i) = self.index_of(id) else {
            return false;
        };
        if self.now[i] == p {
            return false;
        }
        self.now[i] = p;
        true
    }

    /// Appends `New profile` (`New profile 2`, … while the name is taken).
    pub(super) fn add(&mut self) -> RowId {
        let mut p = Profile::default();
        p.name = self.free_name(NEW_PROFILE, "");
        self.insert(self.now.len(), p)
    }

    /// Inserts a copy of the row `id` below it, named `<name> copy` (`<name>
    /// copy 2`, …, cut to the longest name), with no shortcut of its own,
    /// since two profiles cannot share one. `None` for a row that is gone.
    pub(super) fn duplicate(&mut self, id: RowId) -> Option<RowId> {
        let i = self.index_of(id)?;
        let mut p = self.now[i].clone();
        p.name = self.free_name(&p.name, COPY);
        p.shortcut = None;
        Some(self.insert(i + 1, p))
    }

    /// Inserts `p` at `i` as a new row.
    fn insert(&mut self, i: usize, p: Profile) -> RowId {
        let id = self.fresh_id();
        self.now.insert(i, p);
        self.rows.insert(i, Row { id, was: None });
        self.clear_notes();
        id
    }

    /// `stem` with `word` after it, then with `word 2`, `word 3`, …: the
    /// first no row has, `stem` cut so the whole fits [`NAME_MAX`].
    fn free_name(&self, stem: &str, word: &str) -> String {
        let named = |n: usize| {
            let suffix = match n {
                1 => word.to_owned(),
                n => format!("{word} {n}"),
            };
            let room = NAME_MAX.saturating_sub(suffix.chars().count());
            let cut: String = stem.chars().take(room).collect();
            cut + &suffix
        };
        // Each number gives a different name, and only `len` are taken, so
        // one of the first `len + 1` is free.
        (1..=self.now.len() + 1)
            .map(named)
            .find(|name| self.now.iter().all(|p| p.name != *name))
            .unwrap_or_else(|| named(1))
    }

    /// Moves or removes a row. Removing the last profile is refused: a list
    /// needs one. False when nothing changed.
    pub(super) fn move_row(&mut self, op: ListOp) -> bool {
        if matches!(op, ListOp::Remove(_)) && self.now.len() <= 1 {
            return false;
        }
        if !op.apply(&mut self.now) {
            return false;
        }
        // The same op on a list of the same length: it applies too.
        op.apply(&mut self.rows);
        self.clear_notes();
        true
    }
}

/// What each profile's shortcut in `s` shows, in list order: its own chord
/// as [`chord_text`] shows it (as written if it does not read),
/// `Automatic (<chord>)` for the chord its place gives it, or `Automatic
/// (none free)`. A list that does not resolve places no chord; a `[keys]`
/// that does not resolve reads as the defaults, as the clash query reads it.
pub(crate) fn shortcut_texts(s: &Settings) -> Vec<String> {
    shortcuts_shown(s)
        .into_iter()
        .map(|(_, text)| text)
        .collect()
}

/// Each profile's shortcut in `s`, the chord when there is one, with what
/// its row shows ([`shortcut_texts`]).
pub(crate) fn shortcuts_shown(s: &Settings) -> Vec<(Option<Chord>, String)> {
    let actions = bindings(&s.keys).unwrap_or_else(|_| default_bindings());
    let placed = profile_bindings(&s.profiles, &actions).unwrap_or_default();
    s.profiles
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let place = placed.iter().find(|(_, j)| *j == i).map(|(c, _)| c);
            match (&p.shortcut, place) {
                (Some(own), _) => match parse_chord(own) {
                    Ok(c) => {
                        let text = chord_text(&c);
                        (Some(c), text)
                    }
                    // Unreadable: the file's error says so; shown as written.
                    Err(_) => (None, own.clone()),
                },
                (None, Some(c)) => (Some(c.clone()), format!("Automatic ({})", chord_text(c))),
                (None, None) => (None, NONE_FREE.to_owned()),
            }
        })
        .collect()
}

/// The tests' profiles, shared with the draft's tests.
#[cfg(test)]
pub(super) mod test_support {
    use jetty_config::Profile;

    /// A profile named `name`, every other key at its default.
    pub(crate) fn named(name: &str) -> Profile {
        let mut p = Profile::default();
        p.name = name.to_owned();
        p
    }

    /// `[Shell, Notes, Box]`: Shell has no command; Notes runs `nvim
    /// notes.md` on its own `ctrl+shift+k`; Box runs `ssh "my box"`.
    pub(crate) fn base_list() -> Vec<Profile> {
        let mut notes = named("Notes");
        notes.command = Some(vec!["nvim".into(), "notes.md".into()]);
        notes.shortcut = Some("ctrl+shift+k".into());
        let mut b = named("Box");
        b.command = Some(vec!["ssh".into(), "my box".into()]);
        vec![named("Shell"), notes, b]
    }
}

#[cfg(test)]
mod tests;
