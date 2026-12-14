//! What a new read of the file does to the draft ([`Draft::rebase`]): the
//! edits the new file already holds go, the profile rows follow the file,
//! and a kept edit the loader would refuse against it is undone, its row
//! noting why.

use jetty_config::{Settings, entries, profile_problems};

use super::{DEFAULT_PROFILE, Draft, index_of_key};
use crate::settings_dialog::locked::LockedBy;
use crate::settings_dialog::shortcuts::{MENU_CHORD_MODIFIERS, MENU_CHORDS_NOTE};

impl Draft {
    /// Adopts a new base (the file changed), keeping the edits. An edit the
    /// new base already holds is dropped. The profile rows follow the file
    /// ([`ProfilesDraft`]'s reload rule). Then a kept edit the loader would
    /// refuse against it is dropped, its row noting why: the menu chord
    /// modifiers first, then the shortcuts, then the profiles; the passes
    /// repeat while the profiles' drops a profile edit, since that profile
    /// takes the file's chord back.
    ///
    /// While the new read has an error in `[keys]` or `[[profiles]]`
    /// (`locked`), the edits of the rows that makes read-only (every
    /// action's shortcut, the menu chord modifiers', `default_profile`'s and
    /// the whole profile list) all go, each row noting the error, so Save
    /// can still write the rest.
    pub(crate) fn rebase(&mut self, base: Settings, locked: Option<LockedBy>) {
        self.revision += 1;
        self.edits
            .retain(|&i, v| entries().get(i).is_some_and(|e| *v != e.read(&base)));
        if let Some(locked) = locked {
            self.undo_locked(base, locked);
            return;
        }
        self.profiles.rebase(&base.profiles);
        self.base = base;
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
    /// problem the base's do not, the edit of the profile it names (else
    /// the first edited profile) is dropped, noting it, and
    /// `default_profile` follows the profile's name back. With no edited
    /// profile left, the list goes back to the file's. Whether it dropped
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
                .or_else(|| self.profiles.first_edited());
            let Some((from, back)) = at.and_then(|i| self.profiles.undo(i)) else {
                // No edited profile: only the user's moves and deletions
                // are left (the file removed every profile they kept).
                if !self.profiles.is_dirty() {
                    return dropped;
                }
                self.profiles.reset();
                return true;
            };
            self.follow_default(&from, back.as_deref().unwrap_or(""));
            dropped = true;
        }
    }
}
