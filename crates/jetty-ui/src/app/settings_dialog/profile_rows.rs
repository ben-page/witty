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
}
