//! The dialog's draft: edits over a base `Settings`, none applied until Save:
//! the catalogue's, and the Shortcuts page's ([`ShortcutDraft`]).

use std::collections::BTreeMap;

use jetty_config::{Action, Entry, SettingEdit, SettingValue, Settings, ShortcutOwner, entries};

use super::shortcuts::{LockedBy, MENU_CHORD_MODIFIERS, MENU_CHORDS_NOTE, ShortcutDraft};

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
/// so they stay in catalogue order, and the shortcuts'.
pub(crate) struct Draft {
    base: Settings,
    edits: BTreeMap<usize, SettingValue>,
    shortcuts: ShortcutDraft,
    /// The note on each catalogue row whose edit a reload undid, by
    /// catalogue index; it clears on the row's next edit.
    notes: BTreeMap<usize, &'static str>,
    /// Counts the changes: each edit (or reach for the shortcut edits to
    /// change) and each rebase.
    revision: u64,
}

impl Draft {
    pub(crate) fn new(base: Settings) -> Self {
        Self {
            base,
            edits: BTreeMap::new(),
            shortcuts: ShortcutDraft::default(),
            notes: BTreeMap::new(),
            revision: 0,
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
        let Some(i) = index_of(e) else { return };
        self.revision += 1;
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
        for &holder in holders {
            match holder {
                ShortcutOwner::Action(a) => self.shortcuts.set(&self.base, a, None),
                ShortcutOwner::Profile(i) => self.shortcuts.make_automatic(&self.base, i),
                // `ShortcutOwner` is `#[non_exhaustive]`: an owner added
                // later holds nothing here until the draft knows it.
                _ => {}
            }
        }
        self.set(e, v);
    }

    pub(crate) fn is_changed(&self, e: &Entry) -> bool {
        index_of(e).is_some_and(|i| self.edits.contains_key(&i))
    }

    /// Whether any edit is held, a shortcut's included.
    pub(crate) fn is_dirty(&self) -> bool {
        !self.edits.is_empty() || self.shortcuts.is_dirty()
    }

    /// The shortcut edits.
    pub(crate) fn shortcuts(&self) -> &ShortcutDraft {
        &self.shortcuts
    }

    /// A number that changes with each change to the draft (an edit, a
    /// reach for the shortcut edits to change, a rebase): what was asked of
    /// an older revision may no longer hold.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The shortcut edits, to change.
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

    /// Adopts a new base (the file changed), keeping the edits. An edit the
    /// new base already holds is dropped, and so is a kept edit the loader
    /// would refuse against it (the menu chord modifiers first, then the
    /// shortcuts), its row noting why. While the new read has an error in
    /// `[keys]` or `[[profiles]]` (`locked`), the edits of the rows that
    /// makes read-only (every shortcut's and the menu chord modifiers')
    /// all go, each row noting the error, so Save can still write the
    /// rest.
    pub(crate) fn rebase(&mut self, base: Settings, locked: Option<LockedBy>) {
        self.revision += 1;
        self.edits
            .retain(|&i, v| entries().get(i).is_some_and(|e| *v != e.read(&base)));
        if let Some(locked) = locked {
            let note = locked.undone_note();
            self.shortcuts.undo(&base, note);
            if let Some(i) = index_of_key(MENU_CHORD_MODIFIERS)
                && self.edits.remove(&i).is_some()
            {
                self.notes.insert(i, note);
            }
            self.base = base;
            return;
        }
        let modifiers = index_of_key(MENU_CHORD_MODIFIERS)
            .and_then(|i| Some((i, entries().get(i)?, self.edits.get(&i)?)));
        let menus = modifiers.map(|(_, e, v)| {
            let mut with = base.clone();
            e.write(&mut with, v);
            with.menus
        });
        let kept = self.shortcuts.rebase(&base, menus.as_ref());
        if let (Some((i, _, _)), false) = (modifiers, kept) {
            self.edits.remove(&i);
            self.notes.insert(i, MENU_CHORDS_NOTE);
        }
        self.base = base;
    }

    /// The base plus the edits whose entry previews.
    pub(crate) fn preview(&self) -> Settings {
        let mut s = self.base.clone();
        for (&i, v) in &self.edits {
            if let Some(e) = entries().get(i).filter(|e| e.previews) {
                e.write(&mut s, v);
            }
        }
        s
    }

    /// The base with every edit: the catalogue's, previewing or not, and
    /// the shortcuts'. What the file would load after Save.
    pub(crate) fn candidate(&self) -> Settings {
        let mut s = self.base.clone();
        for (&i, v) in &self.edits {
            if let Some(e) = entries().get(i) {
                e.write(&mut s, v);
            }
        }
        self.shortcuts.apply(&mut s);
        s
    }

    /// Every edit: the catalogue's in catalogue order, then the shortcuts'.
    pub(crate) fn edits(&self) -> Vec<SettingEdit> {
        let catalogue = self
            .edits
            .iter()
            .filter_map(|(&i, v)| entries().get(i).map(|e| e.edit(v)));
        catalogue.chain(self.shortcuts.edits(&self.base)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetty_config::entry;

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
        let chord = jetty_config::parse_chord("ctrl+alt+t").unwrap();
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
