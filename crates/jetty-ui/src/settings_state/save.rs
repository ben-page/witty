//! The settings dialog's pending Save: the Save the file has not answered yet,
//! held by the window, and the methods that send, hold, take and compare it.

use jetty_config::{Action, SettingEdit, Settings, entry};

use super::{SettingsState, next_font_px};

/// The key of a profile's own shortcut in a profile edit.
const PROFILE_SHORTCUT: &str = "profiles.shortcut";

/// A Save the file has not answered yet. The window holds it, not the
/// dialog, so it applies whatever becomes of the dialog that saved; the
/// answer comes with the file's reads ([`jetty_config::FileRead::Saved`]).
pub(crate) struct PendingSave {
    /// The edits the Save handed to the file: the keys a failure with no
    /// file read after it (the writer stopped) puts back
    /// ([`SettingsState::without_save`]).
    edits: Vec<SettingEdit>,
    /// The saving dialog's base, the settings from before the Save: the
    /// values its keys go back to.
    base: Settings,
    /// Whether a read of the file applied while the Save was pending
    /// ([`SettingsState::reload`]): the window then shows the file, which
    /// a failure leaves as it is. Reads come from the writer thread, in
    /// order, so one that applied was made before the Save's write.
    read_applied: bool,
    /// The window's font size when the saving dialog opened (it may have
    /// been zoomed), put back after a failure with that dialog gone.
    opened_font_px: f32,
    /// The window's font size when Save was pressed: a failure puts
    /// `opened_font_px` back only if the window still shows this, so a zoom
    /// since then is kept.
    saved_font_px: f32,
}

impl PendingSave {
    /// Notes that a read of the file applied while this Save was pending.
    pub(super) fn mark_read_applied(&mut self) {
        self.read_applied = true;
    }

    /// The font size the saving dialog opened with, following the file's
    /// size from the base's to `loaded_now` as any window's would (a zoomed
    /// one keeps its zoom).
    pub(crate) fn opened_font_px_after(&self, loaded_now: f32) -> f32 {
        next_font_px(self.opened_font_px, self.base.font.size_px, loaded_now)
    }
}

impl SettingsState {
    /// Hands `edits` to the file as one write at once (the settings
    /// dialog's Save) and holds it, with a copy of `edits`, until the
    /// answer. `base` is the saving dialog's base and `opened_font_px` the
    /// font size it opened with. False, holding nothing, when nothing will
    /// answer (no port, or it refused).
    pub(crate) fn save_now(
        &mut self,
        edits: Vec<SettingEdit>,
        base: Settings,
        opened_font_px: f32,
    ) -> bool {
        let held = edits.clone();
        let sent = self.port.as_ref().is_some_and(|p| p.save_now(edits));
        if sent {
            self.hold(held, base, opened_font_px);
        }
        sent
    }

    /// Holds a Save of `edits` as pending.
    fn hold(&mut self, edits: Vec<SettingEdit>, base: Settings, opened_font_px: f32) {
        self.pending_save = Some(PendingSave {
            edits,
            base,
            read_applied: false,
            opened_font_px,
            saved_font_px: self.font_px,
        });
    }

    /// Holds a Save as pending without sending anything: what
    /// [`Self::save_now`] leaves, for a test that answers it itself.
    #[cfg(test)]
    pub(crate) fn hold_save(
        &mut self,
        edits: Vec<SettingEdit>,
        base: Settings,
        opened_font_px: f32,
    ) {
        self.hold(edits, base, opened_font_px);
    }

    /// The settings to put back after `save` failed with no file read after
    /// it (the writer stopped): the file's values as the window keeps them,
    /// with each key the Save named set back to its base's value: a
    /// catalogue key, an action's `[keys]` override, a profile's shortcut.
    /// When a read of the file applied while the Save was pending, the
    /// window already shows the file, and nothing is set back. A menu choice
    /// of a key the Save did not name stays; a choice of one of its keys goes
    /// back to the base's value with it.
    pub(crate) fn without_save(&self, save: &PendingSave) -> Settings {
        let mut s = self.file.clone();
        if !save.read_applied {
            for edit in &save.edits {
                put_back(&mut s, &save.base, edit);
            }
        }
        s
    }

    /// Whether a Save is waiting for its answer.
    pub(crate) fn is_saving(&self) -> bool {
        self.pending_save.is_some()
    }

    /// The pending Save, taken for its answer.
    pub(crate) fn take_save(&mut self) -> Option<PendingSave> {
        self.pending_save.take()
    }

    /// Whether the window's font size moved since `save`'s Save was
    /// pressed (a zoom, or a reload that resized it).
    pub(crate) fn zoomed_since(&self, save: &PendingSave) -> bool {
        save.saved_font_px.to_bits() != self.font_px.to_bits()
    }
}

/// Sets the key `edit` names in `s` back to its value in `base`: a profile's
/// shortcut (the profile matched by name), an action's `[keys]` override, or
/// a catalogue entry.
fn put_back(s: &mut Settings, base: &Settings, edit: &SettingEdit) {
    if let Some(name) = &edit.profile {
        if edit.key == PROFILE_SHORTCUT
            && let Some(was) = base.profiles.iter().find(|p| p.name == *name)
        {
            for p in s.profiles.iter_mut().filter(|p| p.name == *name) {
                p.shortcut.clone_from(&was.shortcut);
            }
        }
    } else if let Some(a) = Action::ALL.iter().find(|a| a.key_path() == edit.key) {
        match base.keys.0.get(a.name()) {
            Some(text) => s.keys.0.insert(a.name().to_owned(), text.clone()),
            None => s.keys.0.remove(a.name()),
        };
    } else if let Some(e) = entry(edit.key) {
        e.write(s, &e.read(base));
    }
}
