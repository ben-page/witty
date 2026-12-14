//! What a new read of the file does to the draft ([`Draft::rebase`]): the
//! edits the new file already holds go, the profile rows follow the file,
//! and a kept edit the loader would refuse against it is undone, its row
//! noting why.

use jetty_config::{Entry, Profile, SettingValue, Settings, entries, entry, profile_problems};

use super::{DEFAULT_PROFILE, Draft, index_of_key};
use crate::settings_dialog::locked::LockedBy;
use crate::settings_dialog::shortcuts::{MENU_CHORD_MODIFIERS, MENU_CHORDS_NOTE};

/// The note on the Default profile row when a reload undid its change: the
/// profile it named went, or came back.
pub(super) const PROFILES_CHANGED_NOTE: &str =
    "config.toml changed [[profiles]]; your change was undone.";

impl Draft {
    /// Adopts a new base (the file changed), keeping the edits. An edit the
    /// new base already holds is dropped. The profile rows follow the file
    /// ([`ProfilesDraft`](crate::settings_dialog::profiles::ProfilesDraft)'s
    /// reload rule), and `default_profile` is settled to a profile the list
    /// has ([`Self::settle_default`], noting [`PROFILES_CHANGED_NOTE`]). Then
    /// a kept edit the loader would refuse against it is dropped, its row
    /// noting why: the menu chord modifiers first, then the shortcuts, then
    /// the profiles (settling `default_profile` again after each); the
    /// passes repeat while the profiles' drops a profile edit, since that
    /// profile takes the file's chord back.
    ///
    /// While the new read has an error in `[keys]`, `[[profiles]]` or `[menus]`
    /// (`locked`), the edits of the rows that makes read-only (every action's
    /// shortcut, the menu chord modifiers', `default_profile`'s and the whole
    /// profile list) all go, each row noting the error, so Save can still write
    /// the rest.
    pub(crate) fn rebase(&mut self, base: Settings, locked: Option<LockedBy>) {
        self.revision += 1;
        // The profile notes describe the last reload that changed something.
        if base != self.base || locked != self.lock {
            self.profiles.clear_notes();
        }
        self.lock = locked;
        self.edits
            .retain(|&i, v| entries().get(i).is_some_and(|e| *v != e.read(&base)));
        if let Some(locked) = locked {
            self.undo_locked(base, locked);
            return;
        }
        self.profiles.rebase(&base.profiles);
        self.base = base;
        // The loader reports one whole-file pair at a time, a dangling
        // default before a menu chord: settled first, it hides no clash.
        self.settle_default();
        loop {
            self.rebase_shortcuts();
            if !self.drop_profile_clashes() {
                break;
            }
        }
    }

    /// The rebase onto `base` while `locked`: the shortcut edits, the
    /// menu chord modifiers' and `default_profile`'s go, each row noting
    /// `locked`, and every profile edit goes (the list is the file's), each
    /// profile the user changed noted.
    fn undo_locked(&mut self, base: Settings, locked: LockedBy) {
        let note = locked.undone_note();
        self.shortcuts.undo(&base, note);
        for key in [MENU_CHORD_MODIFIERS, DEFAULT_PROFILE] {
            if let Some(i) = index_of_key(key)
                && self.edits.remove(&i).is_some()
            {
                self.notes.insert(i, note);
            }
        }
        self.profiles
            .undo_all(&base.profiles, |name| locked.profile_note(name));
        self.base = base;
    }

    /// The menu chord modifiers' and the shortcuts' pass of a rebase, over
    /// the base with the draft's profiles.
    fn rebase_shortcuts(&mut self) {
        let modifiers = index_of_key(MENU_CHORD_MODIFIERS)
            .and_then(|i| Some((i, entries().get(i)?, self.edits.get(&i)?)));
        let menus = modifiers.map(|(_, e, v)| {
            let mut with = self.base.clone();
            e.write(&mut with, v);
            with.menus
        });
        let mut over = self.base.clone();
        over.profiles = self.profiles.list().to_vec();
        let kept = self.shortcuts.rebase(&over, menus.as_ref());
        if let (Some((i, _, _)), false) = (modifiers, kept) {
            self.edits.remove(&i);
            self.notes.insert(i, MENU_CHORDS_NOTE);
        }
    }

    /// The profiles' pass of a rebase: while the candidate's profiles have a
    /// problem the base's do not, an edit is dropped, noting it: the edit of
    /// the profile the problem names, else the edit whose undoing clears
    /// the problem (a clash the loader places on a profile the file
    /// added), else the first edited profile's. `default_profile` follows
    /// the profile's name back, or goes back to the file's when the undone
    /// row goes, then is settled. With no edited profile left, the list goes back to the
    /// file's, each change the user made noted, and so does a
    /// `default_profile` the user's deletion removed. Whether it dropped
    /// any.
    fn drop_profile_clashes(&mut self) -> bool {
        let known: Vec<String> = profile_problems(&self.base)
            .into_iter()
            .map(|p| p.message)
            .collect();
        let mut dropped = false;
        loop {
            let Some(problem) = profile_problems(&self.candidate())
                .into_iter()
                .find(|p| !known.contains(&p.message))
            else {
                return dropped;
            };
            let at = problem
                .index
                .filter(|&i| self.profiles.is_edited(i))
                .or_else(|| self.edit_behind(&problem.message))
                .or_else(|| self.profiles.first_edited());
            let Some((from, back)) = at.and_then(|i| self.profiles.undo(i)) else {
                // No edited profile: only the user's moves and deletions
                // are left (the file removed every profile they kept).
                if !self.profiles.is_dirty() {
                    return dropped;
                }
                let file = self.base.profiles.clone();
                self.profiles.undo_all(&file, |name| {
                    format!(
                        "config.toml changed [[profiles]]; your changes to \"{name}\" were undone."
                    )
                });
                self.drop_default_edit(|name, _| name.is_empty());
                self.settle_default();
                return true;
            };
            match back {
                Some(name) => self.follow_default(&from, &name),
                None => self.default_back(&from),
            }
            self.settle_default();
            dropped = true;
        }
    }

    /// The first edited profile row whose undoing alone clears the problem
    /// `message` from the candidate.
    fn edit_behind(&self, message: &str) -> Option<usize> {
        let mut over = self.candidate();
        (0..self.profiles.list().len())
            .filter(|&i| self.profiles.is_edited(i))
            .find(|&i| {
                let mut scratch = self.profiles.clone();
                if scratch.undo(i).is_none() {
                    return false;
                }
                over.profiles = scratch.list().to_vec();
                !profile_problems(&over).iter().any(|p| p.message == message)
            })
    }

    /// Gives `default_profile` the file's value back ([`Self::file_default`])
    /// if the draft's names `from`: a row the user added and made the
    /// default went.
    fn default_back(&mut self, from: &str) {
        let Some(e) = entry(DEFAULT_PROFILE) else {
            return;
        };
        if self.value(e) == SettingValue::Str(from.to_owned()) {
            let file = self.file_default(e);
            self.put(e, file);
        }
    }

    /// Settles `default_profile` (ruling P9): while the draft's names a
    /// profile the draft's list does not have, it becomes the file's value
    /// ([`Self::file_default`]), noting the row. So the candidate never holds
    /// a dangling default while clashes are judged, nor does Save.
    fn settle_default(&mut self) {
        let Some(e) = entry(DEFAULT_PROFILE) else {
            return;
        };
        if self.names_a_profile(&self.value(e)) {
            return;
        }
        let file = self.file_default(e);
        self.put(e, file);
        if let Some(i) = index_of_key(DEFAULT_PROFILE) {
            self.notes.insert(i, PROFILES_CHANGED_NOTE);
        }
    }

    /// The file's `default_profile` (`e`) if the draft's list has that
    /// profile, else `""` (no key: the first profile).
    fn file_default(&self, e: &Entry) -> SettingValue {
        let file = e.read(&self.base);
        if self.names_a_profile(&file) {
            file
        } else {
            SettingValue::Str(String::new())
        }
    }

    /// Whether `v`, a `default_profile` value, is no key or names a
    /// profile in the draft's list.
    fn names_a_profile(&self, v: &SettingValue) -> bool {
        match v {
            SettingValue::Str(name) => {
                name.is_empty() || self.profiles.list().iter().any(|p| p.name == *name)
            }
            _ => true,
        }
    }

    /// Drops the `default_profile` edit if `stale` picks the name it gives,
    /// against the draft's profiles, noting it on the row.
    fn drop_default_edit(&mut self, stale: impl FnOnce(&str, &[Profile]) -> bool) {
        let Some(i) = index_of_key(DEFAULT_PROFILE) else {
            return;
        };
        if let Some(SettingValue::Str(name)) = self.edits.get(&i)
            && stale(name, self.profiles.list())
        {
            self.edits.remove(&i);
            self.notes.insert(i, PROFILES_CHANGED_NOTE);
        }
    }
}
