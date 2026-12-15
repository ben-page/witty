//! What the dialog holds for the profile rows: their typed fields, the page of
//! one, and the problem that holds Save back.

use super::SettingsDialog;

impl SettingsDialog {
    /// Forgets what the dialog holds for profile rows the draft no longer
    /// has: their typed fields, and the page of one.
    pub(super) fn forget_gone_rows(&mut self) {
        let profiles = self.draft.profiles();
        self.profile_fields
            .retain(|id| profiles.index_of(id).is_some());
        if self
            .profile_page
            .is_some_and(|id| profiles.index_of(id).is_none())
        {
            self.profile_page = None;
        }
    }

    /// Why Save is held back by a text: the first catalogue field with a
    /// problem says `<label> has an error: fix it to save`, else the first
    /// profile in the list with a field problem says `Profile "<name>" has
    /// an error: fix it to save`, `<name>` being the draft's. `None` while
    /// every text is a value.
    pub(super) fn field_problem(&self) -> Option<String> {
        if let Some(e) = self.fields.first_problem() {
            return Some(format!("{} has an error: fix it to save", e.label));
        }
        let profiles = self.draft.profiles();
        let order = (0..profiles.list().len()).filter_map(|i| profiles.id_at(i));
        let id = self.profile_fields.first_problem(order)?;
        let name = profiles
            .index_of(id)
            .and_then(|i| profiles.list().get(i))
            .map_or("", |p| p.name.as_str());
        Some(format!("Profile \"{name}\" has an error: fix it to save"))
    }

    /// Checks again the profile fields with a problem when the draft changed
    /// since the last check: another edit (a rename, a reload) may have made
    /// a text valid. Each text that passes reaches the draft, in the list's
    /// order, before the next is checked, so the checks settle: the revision
    /// the changes make is the one stored. Nothing is checked while a table is
    /// locked (the pages are read-only then). True when the draft changed.
    pub(super) fn recheck_profile_fields(&mut self) -> bool {
        let revision = self.draft.revision();
        if revision == self.fields_checked_at || self.draft.lock().is_some() {
            return false;
        }
        let mut candidate = self.draft.candidate();
        let profiles = self.draft.profiles();
        let order: Vec<_> = (0..profiles.list().len())
            .filter_map(|i| profiles.id_at(i).map(|id| (id, i)))
            .collect();
        let accepted = self.profile_fields.recheck(&mut candidate, &order);
        let mut changed = false;
        for (id, p) in accepted {
            changed |= self.draft.set_profile(id, p);
        }
        self.fields_checked_at = self.draft.revision();
        changed
    }
}
