//! The settings dialog's pending Save: the Save the file has not answered yet,
//! held by the window, and the methods that send, hold, take and compare it.

use witty_config::{Action, SettingEdit, Settings, entry};

use super::{SettingsState, next_font_px};

/// The key of the profile list's edit ([`SettingEdit::profiles`]).
const PROFILES: &str = "profiles";

/// A Save the file has not answered yet. The window holds it, not the
/// dialog, so it applies whatever becomes of the dialog that saved; the
/// answer comes with the file's reads ([`witty_config::FileRead::Saved`]).
pub(crate) struct PendingSave {
    /// The edits the Save handed to the file: the keys a reload holds
    /// while [`Self::kept`], and the keys a failure with no file read after
    /// it (the writer stopped) puts back ([`SettingsState::without_save`]).
    edits: Vec<SettingEdit>,
    /// The saving dialog's base, the settings from before the Save: the
    /// values its keys go back to when no read of the file applied since.
    base: Settings,
    /// Whether the saving dialog closed with its preview kept
    /// ([`SettingsState::keep_preview`]): a reload then keeps each of the
    /// Save's keys at the window's value (the Save's for a previewed key, the
    /// window's from before the Save for the rest).
    /// Reads come from the writer thread, in order, so a read that applies
    /// while the Save is pending was made before the Save's write.
    kept: bool,
    /// The file as the last read applied while the Save was pending read
    /// it, before anything was held ([`SettingsState::reload`]): the values
    /// the Save's keys go back to after a failure with no read after it.
    last_read: Option<Settings>,
    /// The window's font size when the saving dialog opened (it may have
    /// been zoomed), put back after a failure with that dialog gone.
    opened_font_px: f32,
    /// The window's font size when Save was pressed: a failure puts
    /// `opened_font_px` back only if the window still shows this, so a zoom
    /// since then is kept.
    saved_font_px: f32,
}

impl PendingSave {
    /// Notes that the saving dialog closed with its preview kept.
    pub(super) fn mark_kept(&mut self) {
        self.kept = true;
    }

    /// A read of the file applied while this Save was pending: `read` as
    /// read, `held` as the window keeps it, over `shown`, the window's
    /// values before it. Once the saving dialog closed with its preview
    /// kept, each of the Save's keys in `held` keeps its value in `shown`:
    /// the file still has the value from before the Save.
    pub(super) fn on_read(&mut self, read: Settings, held: &mut Settings, shown: &Settings) {
        if self.kept {
            for edit in &self.edits {
                put_back(held, shown, edit);
            }
        }
        self.last_read = Some(read);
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
            kept: false,
            last_read: None,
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
    /// with each key the Save named set back to its value in the last read
    /// of the file applied while the Save was pending, or with none to its
    /// base's value: a catalogue key, an action's `[keys]` override, the
    /// profile list. A menu choice of a key the Save did not name stays; a
    /// choice of one of its keys goes back with it.
    pub(crate) fn without_save(&self, save: &PendingSave) -> Settings {
        let mut s = self.file.clone();
        let from = save.last_read.as_ref().unwrap_or(&save.base);
        for edit in &save.edits {
            put_back(&mut s, from, edit);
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

/// Sets the key `edit` names in `s` back to its value in `base`: the profile
/// list, an action's `[keys]` override, or a catalogue entry.
fn put_back(s: &mut Settings, base: &Settings, edit: &SettingEdit) {
    if edit.key == PROFILES {
        s.profiles.clone_from(&base.profiles);
    } else if let Some(a) = Action::ALL.iter().find(|a| a.key_path() == edit.key) {
        match base.keys.0.get(a.name()) {
            Some(text) => s.keys.0.insert(a.name().to_owned(), text.clone()),
            None => s.keys.0.remove(a.name()),
        };
    } else if let Some(e) = entry(edit.key) {
        e.write(s, &e.read(base));
    }
}
