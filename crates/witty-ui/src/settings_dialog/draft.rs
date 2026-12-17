//! The dialog's draft: edits over a base `Settings`, none applied until Save:
//! the catalogue's, the Shortcuts page's ([`ShortcutDraft`]) and the profile
//! list's ([`ProfilesDraft`]).
//!
//! The module: `rebase`, what a new read of the file does to the draft.

use std::collections::BTreeMap;

use witty_config::{
    Action, Chord, Entry, Profile, SettingEdit, SettingValue, Settings, ShortcutOwner, entries,
    entry,
};

use super::list_op::ListOp;
use super::locked::LockedBy;
use super::profiles::{ProfilesDraft, RowId};
use super::shortcuts::ShortcutDraft;

mod rebase;

/// The catalogue key of the default profile, which follows a rename or a
/// delete of the profile it names.
const DEFAULT_PROFILE: &str = "default_profile";

/// The index of `e` in the catalogue, which orders the edits.
fn index_of(e: &Entry) -> Option<usize> {
    index_of_key(e.key)
}

/// The index of the entry `key` in the catalogue.
fn index_of_key(key: &str) -> Option<usize> {
    entries().iter().position(|c| c.key == key)
}

/// A row that can carry a note: an action's on the Shortcuts page, or a
/// catalogue entry's, by key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NoteRow {
    /// An action's shortcut row.
    Action(Action),
    /// A catalogue entry's row.
    Entry(&'static str),
}

/// Edits over a base `Settings`: the catalogue's, keyed by catalogue index
/// so they stay in catalogue order, the shortcuts', and the profile list.
pub(crate) struct Draft {
    base: Settings,
    edits: BTreeMap<usize, SettingValue>,
    shortcuts: ShortcutDraft,
    /// The profile list: every `[[profiles]]` value, a profile's own
    /// shortcut included.
    profiles: ProfilesDraft,
    /// The note on each catalogue row whose edit a reload undid, by
    /// catalogue index; it clears on the row's next edit.
    notes: BTreeMap<usize, &'static str>,
    /// Counts the changes: each edit (or reach for the shortcut edits to
    /// change) and each rebase.
    revision: u64,
    /// The lock of the last rebase: a reload whose read and lock are both
    /// the same changes nothing, so keeps the notes.
    lock: Option<LockedBy>,
}

impl Draft {
    pub(crate) fn new(base: Settings) -> Self {
        let profiles = ProfilesDraft::new(&base.profiles);
        Self {
            base,
            edits: BTreeMap::new(),
            shortcuts: ShortcutDraft::default(),
            profiles,
            notes: BTreeMap::new(),
            revision: 0,
            lock: None,
        }
    }

    pub(crate) fn base(&self) -> &Settings {
        &self.base
    }

    /// The draft value for `e` if there is one, else the base's.
    pub(crate) fn value(&self, e: &Entry) -> SettingValue {
        index_of(e)
            .and_then(|i| self.edits.get(&i))
            .cloned()
            .unwrap_or_else(|| e.read(&self.base))
    }

    /// Sets `e` to `v`. The base's own value removes the edit. The row's
    /// note clears.
    pub(crate) fn set(&mut self, e: &'static Entry, v: SettingValue) {
        if index_of(e).is_some() {
            self.revision += 1;
            self.put(e, v);
        }
    }

    /// [`Self::set`], as part of a change already counted.
    fn put(&mut self, e: &'static Entry, v: SettingValue) {
        let Some(i) = index_of(e) else { return };
        self.notes.remove(&i);
        if v == e.read(&self.base) {
            self.edits.remove(&i);
        } else {
            self.edits.insert(i, v);
        }
    }

    /// Sets `e` to `v` and frees each of `holders`' chords (an action is
    /// left unbound, a profile made Automatic), as one change.
    pub(crate) fn set_freeing(
        &mut self,
        e: &'static Entry,
        v: SettingValue,
        holders: &[ShortcutOwner],
    ) {
        self.free(holders);
        self.set(e, v);
    }

    /// Frees each of `holders`' chords, as part of a change counted by the
    /// caller: an action is left unbound, a profile made Automatic.
    fn free(&mut self, holders: &[ShortcutOwner]) {
        for &holder in holders {
            match holder {
                ShortcutOwner::Action(a) => self.shortcuts.set(&self.base, a, None),
                ShortcutOwner::Profile(i) => {
                    if let (Some(id), Some(p)) =
                        (self.profiles.id_at(i), self.profiles.list().get(i))
                    {
                        let mut p = p.clone();
                        p.shortcut = None;
                        self.put_profile(id, p);
                    }
                }
                // `ShortcutOwner` is `#[non_exhaustive]`: an owner added
                // later holds nothing here until the draft knows it.
                _ => {}
            }
        }
    }

    pub(crate) fn is_changed(&self, e: &Entry) -> bool {
        index_of(e).is_some_and(|i| self.edits.contains_key(&i))
    }

    /// Whether any edit is held, a shortcut's or a profile's included.
    pub(crate) fn is_dirty(&self) -> bool {
        !self.edits.is_empty() || self.shortcuts.is_dirty() || self.profiles.is_dirty()
    }

    /// The shortcut edits.
    pub(crate) fn shortcuts(&self) -> &ShortcutDraft {
        &self.shortcuts
    }

    /// The profile list.
    pub(crate) fn profiles(&self) -> &ProfilesDraft {
        &self.profiles
    }

    /// Sets the profile row `id` to `p`. A rename of the profile the
    /// draft's `default_profile` names renames it there too. False when
    /// nothing changed.
    pub(crate) fn set_profile(&mut self, id: RowId, p: Profile) -> bool {
        let changed = self.put_profile(id, p);
        if changed {
            self.revision += 1;
        }
        changed
    }

    /// Sets the profile row `id` to `p` and frees each of `holders`'
    /// chords (an action is left unbound, a profile made Automatic), as one
    /// change: a profile's page's Replace. False when nothing changed.
    pub(crate) fn set_profile_freeing(
        &mut self,
        id: RowId,
        p: Profile,
        holders: &[ShortcutOwner],
    ) -> bool {
        self.free(holders);
        let changed = self.put_profile(id, p) || !holders.is_empty();
        if changed {
            self.revision += 1;
        }
        changed
    }

    /// Gives the action `a` the chord `chord` (`None`: unbound) and frees
    /// each of `holders`' chords (an action is left unbound, a profile made
    /// Automatic), as one change: the Shortcuts page's Replace.
    pub(crate) fn set_shortcut_freeing(
        &mut self,
        a: Action,
        chord: Option<Chord>,
        holders: &[ShortcutOwner],
    ) {
        self.free(holders);
        self.shortcuts.set(&self.base, a, chord);
        self.revision += 1;
    }

    /// [`Self::set_profile`], as part of a change already counted.
    fn put_profile(&mut self, id: RowId, p: Profile) -> bool {
        let Some(old) = self
            .profiles
            .index_of(id)
            .and_then(|i| self.profiles.list().get(i))
            .map(|old| old.name.clone())
        else {
            return false;
        };
        let new = p.name.clone();
        let changed = self.profiles.set(id, p);
        if changed && new != old {
            self.follow_default(&old, &new);
        }
        changed
    }

    /// Appends a new profile (`New profile`, numbered while taken).
    pub(crate) fn add_profile(&mut self) -> RowId {
        self.revision += 1;
        self.profiles.add()
    }

    /// Inserts a copy of the profile row `id` below it (`<name> copy`, with
    /// no shortcut of its own). `None` for a row that is gone.
    pub(crate) fn duplicate_profile(&mut self, id: RowId) -> Option<RowId> {
        let copy = self.profiles.duplicate(id)?;
        self.revision += 1;
        Some(copy)
    }

    /// Moves or removes a profile row; removing the last is refused.
    /// Removing the profile the draft's `default_profile` names removes the
    /// key, so the first profile is the default. False when nothing changed.
    pub(crate) fn move_profile(&mut self, op: ListOp) -> bool {
        let removed = match op {
            ListOp::Remove(i) => self.profiles.list().get(i).map(|p| p.name.clone()),
            _ => None,
        };
        if !self.profiles.move_row(op) {
            return false;
        }
        self.revision += 1;
        if let Some(name) = removed {
            self.follow_default(&name, "");
        }
        true
    }

    /// Points the draft's `default_profile` at `to` (`""`: no key) if it
    /// names `from`.
    fn follow_default(&mut self, from: &str, to: &str) {
        let Some(e) = entry(DEFAULT_PROFILE) else {
            return;
        };
        if !from.is_empty() && self.value(e) == SettingValue::Str(from.to_owned()) {
            self.put(e, SettingValue::Str(to.to_owned()));
        }
    }

    /// The lock of the last rebase.
    pub(crate) fn lock(&self) -> Option<LockedBy> {
        self.lock
    }

    /// A number that changes with each change to the draft (an edit, a
    /// reach for the shortcut edits to change, a rebase): what was asked of
    /// an older revision may no longer hold.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The shortcut edits, to change (tests set up drafts with it; the pages
    /// go through [`Self::set_shortcut_freeing`]).
    #[cfg(test)]
    pub(crate) fn shortcuts_mut(&mut self) -> &mut ShortcutDraft {
        self.revision += 1;
        &mut self.shortcuts
    }

    /// The note on `row`: why a reload undid its edit.
    pub(crate) fn note(&self, row: NoteRow) -> Option<&str> {
        match row {
            NoteRow::Action(a) => self.shortcuts.note(a),
            NoteRow::Entry(key) => index_of_key(key).and_then(|i| self.notes.get(&i)).copied(),
        }
    }

    /// The base plus the edits whose entry previews. Profiles do not
    /// preview.
    pub(crate) fn preview(&self) -> Settings {
        let mut s = self.base.clone();
        for (&i, v) in &self.edits {
            if let Some(e) = entries().get(i).filter(|e| e.previews) {
                e.write(&mut s, v);
            }
        }
        s
    }

    /// The base with every edit: the catalogue's, previewing or not, the
    /// shortcuts' and the profile list. What the file would load after
    /// Save.
    pub(crate) fn candidate(&self) -> Settings {
        let mut s = self.base.clone();
        for (&i, v) in &self.edits {
            if let Some(e) = entries().get(i) {
                e.write(&mut s, v);
            }
        }
        s.profiles = self.profiles.list().to_vec();
        self.shortcuts.apply(&mut s);
        s
    }

    /// Every edit: the catalogue's in catalogue order, then the shortcuts',
    /// then the profile list's.
    pub(crate) fn edits(&self) -> Vec<SettingEdit> {
        let catalogue = self
            .edits
            .iter()
            .filter_map(|(&i, v)| entries().get(i).map(|e| e.edit(v)));
        catalogue
            .chain(self.shortcuts.edits())
            .chain(self.profiles.edit())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_dialog::list_op::ListOp;
    use crate::settings_dialog::profiles::test_support::{base_list, named};
    use rebase::PROFILES_CHANGED_NOTE;
    use witty_config::{ChordCheck, check_chord, entry};

    fn e(key: &str) -> &'static Entry {
        entry(key).unwrap()
    }

    fn s(v: &str) -> SettingValue {
        SettingValue::Str(v.into())
    }

    fn with(key: &str, v: &SettingValue) -> Settings {
        let mut b = Settings::default();
        e(key).write(&mut b, v);
        b
    }

    #[test]
    fn setting_the_base_value_removes_the_edit() {
        let mut d = Draft::new(Settings::default());
        let tabs = e("tabs.style");
        assert_eq!(d.value(tabs), s("wrap"));
        d.set(tabs, s("scroll"));
        assert!(d.is_dirty() && d.is_changed(tabs));
        d.set(tabs, s("wrap"));
        assert!(!d.is_dirty() && !d.is_changed(tabs));
        assert_eq!(d.edits().len(), 0);
    }

    #[test]
    fn rebase_keeps_edits_and_adopts_the_rest() {
        let mut d = Draft::new(Settings::default());
        d.set(e("font.size_px"), SettingValue::Float(18.0));
        let mut base = with("tabs.style", &s("scroll"));
        e("font.size_px").write(&mut base, &SettingValue::Float(16.0));
        d.rebase(base, None);
        assert_eq!(d.value(e("font.size_px")), SettingValue::Float(18.0));
        assert_eq!(d.value(e("tabs.style")), s("scroll"));
        let edits = d.edits();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].key, "font.size_px");
    }

    #[test]
    fn rebase_drops_an_edit_the_new_base_already_has() {
        let mut d = Draft::new(Settings::default());
        d.set(e("font.size_px"), SettingValue::Float(18.0));
        d.rebase(with("font.size_px", &SettingValue::Float(18.0)), None);
        assert!(!d.is_dirty());
    }

    #[test]
    fn preview_leaves_out_non_previewing_entries() {
        let mut d = Draft::new(Settings::default());
        assert!(e("colors.scheme").previews && !e("new_terminal").previews);
        d.set(e("colors.scheme"), s("gruvbox-dark"));
        d.set(e("new_terminal"), s("window"));
        let p = d.preview();
        assert_eq!(p.colors.name(), "gruvbox-dark");
        assert_eq!(p.new_terminal, d.base().new_terminal);
        assert_ne!(
            e("new_terminal").read(&p),
            s("window"),
            "default must differ from the edit for this test to mean anything"
        );
    }

    #[test]
    fn a_shortcut_edit_is_dirty_and_saves_after_the_catalogue_edits() {
        let mut d = Draft::new(Settings::default());
        let base = d.base().clone();
        let chord = witty_config::parse_chord("ctrl+alt+t").unwrap();
        d.shortcuts_mut()
            .set(&base, Action::NewTab, Some(chord.clone()));
        assert!(d.is_dirty(), "a shortcut edit alone is dirty");
        assert!(d.preview() == base, "a shortcut does not preview");
        d.set(e("tabs.style"), s("scroll"));
        let keys: Vec<&str> = d.edits().iter().map(|x| x.key).collect();
        assert_eq!(keys, ["tabs.style", "keys.new_tab"]);
        let candidate = d.candidate();
        assert_eq!(
            candidate.keys.0.get("new_tab").map(String::as_str),
            Some("ctrl+alt+t")
        );
        assert_eq!(e("tabs.style").read(&candidate), s("scroll"));
        // No reload undid anything.
        assert_eq!(d.note(NoteRow::Action(Action::NewTab)), None);
        assert_eq!(d.note(NoteRow::Entry("tabs.style")), None);
        d.shortcuts_mut().set(
            &base,
            Action::NewTab,
            crate::settings_dialog::shortcuts::default_chord(Action::NewTab),
        );
        d.set(e("tabs.style"), s("wrap"));
        assert!(!d.is_dirty());
    }

    /// `with(key, v)` holding the profiles `list`.
    fn with_profiles(key: &str, v: &SettingValue, list: Vec<witty_config::Profile>) -> Settings {
        let mut b = with(key, v);
        b.profiles = list;
        b
    }

    /// The settings over the profiles `list`, with no `default_profile`.
    fn over(list: Vec<witty_config::Profile>) -> Settings {
        with_profiles("default_profile", &s(""), list)
    }

    /// The draft's profile at `i` with `edit` applied, set in the draft.
    fn change(d: &mut Draft, i: usize, edit: impl FnOnce(&mut witty_config::Profile)) -> bool {
        let mut p = d.profiles().list()[i].clone();
        edit(&mut p);
        let id = d.profiles().id_at(i).expect("a row");
        d.set_profile(id, p)
    }

    fn names(d: &Draft) -> Vec<&str> {
        d.profiles()
            .list()
            .iter()
            .map(|p| p.name.as_str())
            .collect()
    }

    fn marks(d: &Draft) -> Vec<bool> {
        (0..d.profiles().list().len())
            .map(|i| d.profiles().is_marked(i))
            .collect()
    }

    #[test]
    fn renaming_the_default_profile_renames_default_profile() {
        let mut d = Draft::new(with_profiles("default_profile", &s("Notes"), base_list()));
        let before = d.revision();
        assert!(change(&mut d, 1, |p| p.name = "Work".into()));
        assert_eq!(d.revision(), before + 1, "one change");
        assert_eq!(d.value(e("default_profile")), s("Work"));
        assert!(d.is_changed(e("default_profile")));
        // The profiles edit goes last.
        let keys: Vec<&str> = d.edits().iter().map(|x| x.key).collect();
        assert_eq!(keys, ["default_profile", "profiles"]);
        assert_eq!(d.candidate().default_profile.as_deref(), Some("Work"));
        // Removing it removes the key.
        assert!(d.move_profile(ListOp::Remove(1)));
        assert_eq!(d.value(e("default_profile")), s(""));
        assert!(
            d.edits()
                .iter()
                .any(|x| x.key == "default_profile" && x.value.is_none()),
            "{:?}",
            d.edits()
        );
        // With no default profile, a rename of the first adds no edit.
        let mut d = Draft::new(over(base_list()));
        assert!(change(&mut d, 0, |p| p.name = "Sh".into()));
        let keys: Vec<&str> = d.edits().iter().map(|x| x.key).collect();
        assert_eq!(keys, ["profiles"]);
    }

    #[test]
    fn a_profile_takes_a_chord_from_its_holder_in_one_change() {
        let mut d = Draft::new(over(base_list()));
        let chord = witty_config::parse_chord("ctrl+shift+t").unwrap();
        // From an action: it is left with none.
        let before = d.revision();
        let mut notes = d.profiles().list()[1].clone();
        notes.shortcut = Some("ctrl+shift+t".into());
        let id = d.profiles().id_at(1).expect("Notes' row");
        let holder = ShortcutOwner::Action(Action::NewTab);
        assert!(d.set_profile_freeing(id, notes, &[holder]));
        assert_eq!(d.revision(), before + 1, "one change");
        assert_eq!(d.shortcuts().chord(d.base(), Action::NewTab), None);
        assert_eq!(
            d.candidate().profiles[1].shortcut.as_deref(),
            Some("ctrl+shift+t")
        );
        assert!(
            !matches!(
                check_chord(&d.candidate(), ShortcutOwner::Profile(1), &chord),
                ChordCheck::Taken(_)
            ),
            "no clash"
        );
        // From a profile: it is made Automatic.
        let before = d.revision();
        let mut b = d.profiles().list()[2].clone();
        b.shortcut = Some("ctrl+shift+t".into());
        let id = d.profiles().id_at(2).expect("Box's row");
        assert!(d.set_profile_freeing(id, b, &[ShortcutOwner::Profile(1)]));
        assert_eq!(d.revision(), before + 1, "one change");
        let names_and_shortcuts: Vec<_> = d
            .profiles()
            .list()
            .iter()
            .map(|p| (p.name.as_str(), p.shortcut.as_deref()))
            .collect();
        assert_eq!(
            names_and_shortcuts,
            [
                ("Shell", None),
                ("Notes", None),
                ("Box", Some("ctrl+shift+t"))
            ]
        );
    }

    #[test]
    fn profile_methods_change_the_draft() {
        let mut d = Draft::new(over(base_list()));
        let before = d.revision();
        let added = d.add_profile();
        assert_eq!(d.profiles().index_of(added), Some(3));
        let copy = d.duplicate_profile(added).expect("a copy");
        assert_eq!(d.profiles().index_of(copy), Some(4));
        assert!(d.move_profile(ListOp::Up(4)));
        assert_eq!(d.revision(), before + 3);
        assert!(!d.move_profile(ListOp::Up(0)), "nothing to move");
        assert_eq!(d.revision(), before + 3, "no change, no revision");
        assert!(d.is_dirty());
        assert_eq!(d.candidate().profiles, d.profiles().list());
        assert_eq!(d.preview().profiles, base_list(), "profiles do not preview");
    }

    #[test]
    fn rebase_follows_unedited_profiles_and_keeps_edited_ones() {
        let mut d = Draft::new(over(base_list()));
        assert!(change(&mut d, 1, |p| p.icon = Some("N".into())));
        let notes = d.profiles().list()[1].clone();
        let mut new = base_list();
        new[2].command = Some(vec!["ssh".into(), "other".into()]);
        new[0].name = "Sh".into();
        new.push(named("Extra"));
        d.rebase(over(new.clone()), None);
        assert_eq!(
            d.profiles().list(),
            [new[0].clone(), notes, new[2].clone(), new[3].clone()]
        );
        assert_eq!(marks(&d), [false, true, false, false]);
        assert_eq!(d.profiles().notes(), [] as [String; 0]);
        let id = d.profiles().id_at(1).expect("Notes' row");
        assert_eq!(d.profiles().was(id), Some(&new[1]), "the file's Notes");
    }

    #[test]
    fn rebase_keeps_the_user_s_order_after_a_move() {
        let mut d = Draft::new(over(base_list()));
        assert!(d.move_profile(ListOp::Down(0)));
        let mut new = base_list();
        new.push(named("Extra"));
        d.rebase(over(new), None);
        assert_eq!(names(&d), ["Notes", "Shell", "Box", "Extra"]);
    }

    #[test]
    fn rebase_keeps_a_deleted_profile_deleted() {
        let mut d = Draft::new(over(base_list()));
        assert!(d.move_profile(ListOp::Remove(0)));
        let mut new = base_list();
        new[0].icon = Some(">".into());
        d.rebase(over(new), None);
        assert_eq!(names(&d), ["Notes", "Box"]);
    }

    #[test]
    fn rebase_keeps_an_edited_profile_the_file_removed() {
        let mut d = Draft::new(over(base_list()));
        assert!(change(&mut d, 2, |p| p.icon = Some("B".into())));
        let without_box = base_list()[..2].to_vec();
        d.rebase(over(without_box.clone()), None);
        assert_eq!(names(&d), ["Shell", "Notes", "Box"]);
        let id = d.profiles().id_at(2).expect("Box's row");
        assert_eq!(d.profiles().was(id), None, "an added row now");
        // An unedited Box goes with the file's.
        let mut d = Draft::new(over(base_list()));
        d.rebase(over(without_box), None);
        assert_eq!(names(&d), ["Shell", "Notes"]);
        assert!(!d.is_dirty());
    }

    #[test]
    fn rebase_drops_an_edit_that_now_clashes() {
        let note = "config.toml changed \"Box\"; your changes to it were undone.";
        // A shortcut the file now gives Notes.
        let mut d = Draft::new(over(base_list()));
        assert!(change(&mut d, 2, |p| p.shortcut = Some("ctrl+shift+j".into())));
        let mut new = base_list();
        new[1].shortcut = Some("ctrl+shift+j".into());
        d.rebase(over(new.clone()), None);
        assert_eq!(d.profiles().list(), new);
        assert!(!d.is_dirty());
        assert_eq!(d.profiles().notes(), [note]);
        assert_eq!(witty_config::profile_problems(&d.candidate()), []);
        // A name the file now gives Shell.
        let mut d = Draft::new(over(base_list()));
        assert!(change(&mut d, 2, |p| p.name = "Work".into()));
        let mut new = base_list();
        new[0].name = "Work".into();
        d.rebase(over(new.clone()), None);
        assert_eq!(d.profiles().list(), new);
        assert_eq!(d.profiles().notes(), [note]);
    }

    #[test]
    fn a_dropped_rename_takes_default_profile_back() {
        let mut d = Draft::new(with_profiles("default_profile", &s("Box"), base_list()));
        assert!(change(&mut d, 2, |p| p.name = "Work".into()));
        assert_eq!(d.value(e("default_profile")), s("Work"));
        let mut new = base_list();
        new[0].name = "Work".into();
        d.rebase(with_profiles("default_profile", &s("Box"), new), None);
        assert_eq!(d.value(e("default_profile")), s("Box"));
        assert!(!d.is_dirty(), "{:?}", d.edits());
    }

    #[test]
    fn a_reload_that_leaves_no_profile_gives_the_file_s_list_back() {
        // The user deleted Shell and Notes, the default; the file then
        // drops Box.
        let file = with_profiles("default_profile", &s("Notes"), base_list());
        let mut d = Draft::new(file);
        assert!(d.move_profile(ListOp::Remove(0)));
        assert!(d.move_profile(ListOp::Remove(0)));
        assert_eq!(d.value(e("default_profile")), s(""), "the key removed");
        let without_box = base_list()[..2].to_vec();
        d.rebase(
            with_profiles("default_profile", &s("Notes"), without_box.clone()),
            None,
        );
        assert_eq!(d.profiles().list(), without_box);
        // Notes is back, so the default is the file's again.
        assert!(!d.is_dirty(), "{:?}", d.edits());
        assert_eq!(d.value(e("default_profile")), s("Notes"));
        assert_eq!(
            d.note(NoteRow::Entry("default_profile")),
            Some(PROFILES_CHANGED_NOTE)
        );
        let notes: Vec<String> = ["Shell", "Notes"]
            .into_iter()
            .map(|n| {
                format!("config.toml changed [[profiles]]; your changes to \"{n}\" were undone.")
            })
            .collect();
        assert_eq!(d.profiles().notes(), notes, "each change undone");
    }

    #[test]
    fn a_default_the_file_no_longer_has_goes_back_to_the_file_s() {
        let text = "[[profiles]]\nname = \"Shell\"\n\n[[profiles]]\nname = \"Notes\"\n\n[[profiles]]\nname = \"Box\"\n";
        let without_box = "[[profiles]]\nname = \"Shell\"\n\n[[profiles]]\nname = \"Notes\"\n";
        let mut d = Draft::new(loaded(text));
        d.set(e("default_profile"), s("Box"));
        d.rebase(loaded(without_box), None);
        assert_eq!(names(&d), ["Shell", "Notes"]);
        assert_eq!(d.value(e("default_profile")), s(""));
        assert!(!d.is_dirty(), "{:?}", d.edits());
        assert_eq!(
            d.note(NoteRow::Entry("default_profile")),
            Some(PROFILES_CHANGED_NOTE)
        );
        let path = std::path::Path::new("config.toml");
        let out = witty_config::edit_text(path, without_box, &d.edits()).expect("Save succeeds");
        assert_eq!(loaded(&out), d.candidate(), "{out}");
    }

    #[test]
    fn an_undone_added_default_gives_the_file_s_default_back() {
        // The user adds a profile and makes it the default; the file then
        // adds one of that name.
        let file = with_profiles("default_profile", &s("Notes"), base_list());
        let mut d = Draft::new(file);
        let added = d.add_profile();
        assert_eq!(d.profiles().index_of(added), Some(3));
        d.set(e("default_profile"), s("New profile"));
        let mut new = base_list();
        new.push(named("New profile"));
        d.rebase(
            with_profiles("default_profile", &s("Notes"), new.clone()),
            None,
        );
        assert_eq!(d.profiles().list(), new, "the user's row undone");
        assert_eq!(d.value(e("default_profile")), s("Notes"), "not \"\"");
        assert!(!d.is_dirty(), "{:?}", d.edits());
    }

    /// `edits` saved over `text`: it must be accepted, and load to
    /// `candidate`.
    fn saves(text: &str, d: &Draft) {
        let path = std::path::Path::new("config.toml");
        let out = witty_config::edit_text(path, text, &d.edits()).expect("Save succeeds");
        assert_eq!(loaded(&out), d.candidate(), "{out}");
    }

    /// `[[profiles]]` tables named `names`.
    fn tables(names: &[&str]) -> String {
        let mut out = String::new();
        for n in names {
            out += "[[profiles]]\nname = \"";
            out += n;
            out += "\"\n\n";
        }
        out
    }

    #[test]
    fn a_dangling_default_falls_back_only_to_a_profile_the_list_has() {
        // The user deletes Notes, the default, then picks Box; the file
        // removes Box. The file's Notes is not in the draft's list either.
        let head = "default_profile = \"Notes\"\n\n";
        let text = format!("{head}{}", tables(&["Shell", "Notes", "Box"]));
        let mut d = Draft::new(loaded(&text));
        assert!(d.move_profile(ListOp::Remove(1)), "Notes deleted");
        d.set(e("default_profile"), s("Box"));
        let without_box = format!("{head}{}", tables(&["Shell", "Notes"]));
        d.rebase(loaded(&without_box), None);
        assert_eq!(names(&d), ["Shell"]);
        assert_eq!(d.value(e("default_profile")), s(""), "no key");
        assert_eq!(
            d.note(NoteRow::Entry("default_profile")),
            Some(PROFILES_CHANGED_NOTE)
        );
        saves(&without_box, &d);
    }

    #[test]
    fn an_undone_added_default_never_names_a_deleted_profile() {
        // The user deletes Notes, the default, adds New profile and makes
        // it the default; the file adds its own New profile.
        let head = "default_profile = \"Notes\"\n\n";
        let text = format!("{head}{}", tables(&["Shell", "Notes", "Box"]));
        let mut d = Draft::new(loaded(&text));
        assert!(d.move_profile(ListOp::Remove(1)), "Notes deleted");
        d.add_profile();
        d.set(e("default_profile"), s("New profile"));
        let with_new = format!("{text}{}", tables(&["New profile"]));
        d.rebase(loaded(&with_new), None);
        assert_eq!(names(&d), ["Shell", "Box", "New profile"]);
        assert_eq!(
            d.profiles()
                .was(d.profiles().id_at(2).expect("a row"))
                .map(|p| p.name.as_str()),
            Some("New profile"),
            "the file's row"
        );
        assert_eq!(
            d.value(e("default_profile")),
            s(""),
            "not the deleted Notes"
        );
        saves(&with_new, &d);
    }

    #[test]
    fn a_dangling_default_does_not_hide_a_menu_chord_clash() {
        // Shell's Alt+F is free while the menu chords are Ctrl's alone; the
        // file then makes Alt a menu key and drops Box, the picked default.
        let menus = |m: &str| format!("[menus]\nchord_modifiers = {m}\n\n");
        let text = format!("{}{}", menus("[\"ctrl\"]"), tables(&["Shell", "Box"]));
        let mut d = Draft::new(loaded(&text));
        d.set(e("default_profile"), s("Box"));
        assert!(change(&mut d, 0, |p| p.shortcut = Some("alt+f".into())));
        let new = format!("{}{}", menus("[\"ctrl\", \"alt\"]"), tables(&["Shell"]));
        d.rebase(loaded(&new), None);
        assert_eq!(d.profiles().list()[0].shortcut, None, "Alt+F undone");
        assert_eq!(
            d.profiles().notes(),
            ["config.toml changed \"Shell\"; your changes to it were undone."]
        );
        assert_eq!(d.value(e("default_profile")), s(""));
        assert!(!d.is_dirty(), "{:?}", d.edits());
        saves(&new, &d);
    }

    #[test]
    fn a_clash_on_a_file_added_profile_undoes_the_edit_that_made_it() {
        // Shell's icon and Box's rename are the user's; the file then adds
        // its own "Dev", so the duplicate sits on the file's profile.
        let mut d = Draft::new(over(base_list()));
        assert!(change(&mut d, 0, |p| p.icon = Some("$".into())));
        assert!(change(&mut d, 2, |p| p.name = "Dev".into()));
        let mut new = base_list();
        new.push(named("Dev"));
        d.rebase(over(new.clone()), None);
        assert_eq!(names(&d), ["Shell", "Notes", "Box", "Dev"]);
        assert_eq!(d.profiles().list()[0].icon.as_deref(), Some("$"), "kept");
        assert_eq!(
            d.profiles().notes(),
            ["config.toml changed \"Box\"; your changes to it were undone."]
        );
        assert_eq!(witty_config::profile_problems(&d.candidate()), []);
    }

    #[test]
    fn a_reload_that_changes_something_replaces_the_notes() {
        let note = "config.toml changed \"Box\"; your changes to it were undone.";
        let mut d = Draft::new(over(base_list()));
        assert!(change(&mut d, 2, |p| p.shortcut = Some("ctrl+shift+j".into())));
        let mut new = base_list();
        new[1].shortcut = Some("ctrl+shift+j".into());
        d.rebase(over(new.clone()), None);
        assert_eq!(d.profiles().notes(), [note]);
        // The same read again (a second event for one write) keeps them.
        d.rebase(over(new.clone()), None);
        assert_eq!(d.profiles().notes(), [note]);
        // A read that changes something describes itself.
        new[0].icon = Some("$".into());
        d.rebase(over(new.clone()), None);
        assert_eq!(d.profiles().notes(), [] as [String; 0]);
        // A lock's notes go once the file is fixed, though the values the
        // error held are the same.
        assert!(change(&mut d, 0, |p| p.name = "Sh".into()));
        d.rebase(over(new.clone()), Some(LockedBy::Profiles));
        assert_eq!(
            d.profiles().notes(),
            [LockedBy::Profiles.profile_note("Shell")]
        );
        d.rebase(over(new), None);
        assert_eq!(d.profiles().notes(), [] as [String; 0]);
    }

    /// Every lock.
    const LOCKS: [LockedBy; 4] = [
        LockedBy::Profiles,
        LockedBy::Keys,
        LockedBy::KeysAndProfiles,
        LockedBy::Menus,
    ];

    #[test]
    fn a_lock_undoes_every_profile_edit() {
        let file = with_profiles("default_profile", &s("Notes"), base_list());
        for locked in LOCKS {
            let mut d = Draft::new(file.clone());
            d.set(e("tabs.style"), s("scroll"));
            assert!(change(&mut d, 1, |p| p.name = "Jot".into()));
            assert_eq!(d.value(e("default_profile")), s("Jot"));
            d.add_profile();
            assert!(d.move_profile(ListOp::Remove(2)), "Box deleted");
            assert!(d.move_profile(ListOp::Up(1)), "Jot above Shell");
            d.rebase(file.clone(), Some(locked));
            assert_eq!(d.profiles().list(), base_list(), "{locked:?}");
            // The default_profile edit went too; the catalogue's stays.
            assert_eq!(d.value(e("default_profile")), s("Notes"));
            let keys: Vec<&str> = d.edits().iter().map(|x| x.key).collect();
            assert_eq!(keys, ["tabs.style"], "{locked:?}");
            let notes: Vec<String> = ["Notes", "New profile", "Shell", "Box"]
                .into_iter()
                .map(|n| locked.profile_note(n))
                .collect();
            assert_eq!(d.profiles().notes(), notes, "{locked:?}");
        }
    }

    #[test]
    fn a_keys_error_undoes_a_profile_rename_and_its_shortcut_edit() {
        let mut d = Draft::new(over(base_list()));
        assert!(change(&mut d, 0, |p| p.name = "Sh".into()));
        assert!(change(&mut d, 1, |p| p.shortcut = None));
        d.rebase(over(base_list()), Some(LockedBy::Keys));
        assert_eq!(d.profiles().list(), base_list());
        assert!(!d.is_dirty(), "{:?}", d.edits());
        let notes: Vec<String> = ["Shell", "Notes"]
            .into_iter()
            .map(|n| LockedBy::Keys.profile_note(n))
            .collect();
        assert_eq!(d.profiles().notes(), notes);
    }

    #[test]
    fn a_lock_undoes_the_default_profile_edit() {
        let file = with_profiles("default_profile", &s("Notes"), base_list());
        for locked in LOCKS {
            let mut d = Draft::new(file.clone());
            assert!(d.move_profile(ListOp::Remove(1)), "the default deleted");
            assert!(d.is_changed(e("default_profile")), "the key removed");
            d.rebase(file.clone(), Some(locked));
            assert!(!d.is_dirty(), "{locked:?}: {:?}", d.edits());
            assert_eq!(d.value(e("default_profile")), s("Notes"));
            assert_eq!(
                d.note(NoteRow::Entry("default_profile")),
                Some(locked.undone_note()),
                "{locked:?}"
            );
            assert_eq!(d.profiles().notes(), [locked.profile_note("Notes")]);
        }
    }

    #[test]
    fn a_lock_notes_only_the_user_s_changes() {
        // The file adds Zed first: not the user's, so no note.
        let mut new = vec![named("Zed")];
        new.extend(base_list());
        for locked in LOCKS {
            let mut d = Draft::new(over(base_list()));
            assert!(d.move_profile(ListOp::Up(2)), "Box above Notes");
            d.rebase(over(new.clone()), Some(locked));
            assert_eq!(d.profiles().list(), new, "{locked:?}");
            let notes: Vec<String> = ["Box", "Notes"]
                .into_iter()
                .map(|n| locked.profile_note(n))
                .collect();
            assert_eq!(d.profiles().notes(), notes, "{locked:?}");
        }
    }

    /// What `text` loads to; it must load clean.
    fn loaded(text: &str) -> Settings {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, text).expect("write the fixture");
        let l = witty_config::load(&path, &Settings::default());
        assert!(l.errors.is_empty(), "{text}\n{:?}", l.errors);
        l.settings
    }

    #[test]
    fn a_rename_of_the_default_profile_saves_and_loads_clean() {
        let text = "default_profile = \"Notes\" # mine\n\n[[profiles]]\nname = \"Shell\"\n\n[[profiles]]\nname = \"Notes\" # n\ncommand = [\"nvim\", \"notes.md\"]\nshortcut = \"ctrl+shift+k\"\n";
        let mut d = Draft::new(loaded(text));
        assert!(change(&mut d, 1, |p| {
            p.name = "Work".into();
            p.icon = Some("W".into());
        }));
        let path = std::path::Path::new("config.toml");
        let out = witty_config::edit_text(path, text, &d.edits()).expect("the edit");
        assert_eq!(loaded(&out), d.candidate(), "{out}");
        assert!(out.contains("default_profile = \"Work\" # mine"), "{out}");
        assert!(out.contains("name = \"Work\" # n"), "in place: {out}");
    }

    #[test]
    fn edits_are_in_catalogue_order() {
        let mut d = Draft::new(Settings::default());
        d.set(e("tabs.style"), s("scroll"));
        d.set(e("font.size_px"), SettingValue::Float(18.0));
        d.set(e("colors.scheme"), s("gruvbox-dark"));
        let keys: Vec<&str> = d.edits().iter().map(|x| x.key).collect();
        let order: Vec<usize> = keys
            .iter()
            .map(|k| entries().iter().position(|c| c.key == *k).unwrap())
            .collect();
        assert_eq!(keys.len(), 3);
        assert!(order.windows(2).all(|w| w[0] < w[1]), "{keys:?}");
    }
}
