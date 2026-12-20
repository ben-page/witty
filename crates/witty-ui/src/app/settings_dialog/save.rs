//! The settings dialog's Save path: handing the draft to the writer thread, and
//! applying what comes back from it: a Save's answer, the reloads that arrive
//! on the same channel, a writer that stopped, and a Save that wrote nothing.

use std::time::Duration;

use witty_config::{FileRead, Loaded, SaveOutcome};

use crate::app::{ClientApp, Dialog};
use crate::settings_state::PendingSave;

/// The error shown when no writer thread will answer a Save.
pub(super) const WRITER_STOPPED: &str = "Settings not saved: the settings writer stopped";

/// How often a pending Save's answer is looked for when nothing else asks
/// for a frame (the writer wakes the window when it answers). A writer that
/// hangs keeps this 10 Hz repaint going, and every later Save disabled,
/// until it answers: the writer is serial, so no later Save could be
/// written first anyway.
const SAVE_BACKSTOP: Duration = Duration::from_millis(100);

impl ClientApp {
    /// Save: hands the draft to the writer thread. An empty draft closes
    /// without writing. Does nothing while a Save is pending, or while a
    /// text field's text has a problem, a profile's included (its button is
    /// disabled then): the
    /// window waits for one answer at a time, and never saves a value other
    /// than the one a field shows.
    pub(super) fn save_settings(&mut self) {
        if self.settings.is_saving() {
            return;
        }
        let Some(Dialog::Settings(d)) = self.dialog.as_mut() else {
            return;
        };
        if d.field_problem().is_some() {
            return;
        }
        let edits = d.draft.edits();
        if edits.is_empty() {
            // Nothing previewed: nothing to put back.
            self.close_answered_dialog();
            return;
        }
        d.error = None;
        if self
            .settings
            .save_now(edits, d.draft.base().clone(), d.opened_font_px)
        {
            d.saving = true;
        } else {
            if self.settings.has_port() {
                // Nobody else logs a writer that went away.
                tracing::warn!("settings not saved: the settings writer stopped");
            }
            d.error = Some(WRITER_STOPPED.to_owned());
        }
    }

    /// Applies the reads of the config file that came since the last call,
    /// in the order they were made, so the last applied is the newest file:
    /// a reload as [`Self::apply_reload`], a Save's answer as
    /// [`Self::on_saved`]. With the port stopped (the writer thread ended)
    /// a pending Save fails, as nothing will answer it, and the port is
    /// let go ([`Self::writer_gone`]). Called by `logic`
    /// every frame, so reads apply with no dialog open or the window hidden,
    /// and by the dialog before it draws. While a Save is pending, asks for
    /// a frame after [`SAVE_BACKSTOP`]. Returns whether the dialog that
    /// saved closed.
    pub(in crate::app) fn apply_file_reads(&mut self) -> bool {
        let mut closed = false;
        // Asked before the reads are taken: a thread that had ended by now
        // sent every read it will, so none is left behind when it is let go.
        let gone = self.settings.port_stopped();
        loop {
            match self.settings.try_read() {
                Some(FileRead::Discovered { file, added }) => {
                    self.apply_reload(file);
                    if !added.is_empty() {
                        self.show_notice(format!("Added profiles: {}", added.join(", ")));
                    }
                }
                Some(FileRead::Reload(loaded)) => self.apply_reload(loaded),
                Some(FileRead::Saved(outcome)) => closed |= self.on_saved(outcome),
                None => break,
            }
        }
        if gone {
            self.writer_gone();
        }
        if self.settings.is_saving() {
            // The writer wakes the context when it answers; this is the
            // backstop.
            self.ctx.request_repaint_after(SAVE_BACKSTOP);
        }
        closed
    }

    /// The pending Save's answer, whatever became of the dialog that saved.
    /// A good write applies the file as read back after it, as a reload does
    /// (settings that do not preview take effect here): it closes the dialog
    /// that saved if that is still open; a newer settings dialog stays open,
    /// its edits over the saved file (the reload path's rebase), so closing
    /// that one unsaved cannot put back the settings from before the Save. A
    /// failed write is [`Self::save_failed`]'s. Returns whether the dialog
    /// closed.
    fn on_saved(&mut self, outcome: SaveOutcome) -> bool {
        let Some(pending) = self.settings.take_save() else {
            // No Save is sent without one held; should one come anyway, it
            // is a read of the file like any other.
            let (SaveOutcome::Written(file) | SaveOutcome::Failed { file, .. }) = outcome;
            self.apply_reload(file);
            return false;
        };
        match outcome {
            SaveOutcome::Written(file) => {
                let saver_open =
                    matches!(self.dialog.as_ref(), Some(Dialog::Settings(d)) if d.saving);
                // Saved: nothing to put back. The file goes the reload way,
                // over the preview, with the dialog that saved closed.
                if saver_open {
                    self.close_answered_dialog();
                }
                self.apply_reload(file);
                // What it changed is carried out next frame (`logic`'s
                // prefs, the renderer's changes): ask for it now.
                self.ctx.request_repaint();
                saver_open
            }
            SaveOutcome::Failed { error, file } => {
                // The writer thread has logged it.
                let error = error.to_string();
                let notice = format!("Settings not saved: {error}");
                self.save_failed(&pending, error, notice, Some(file));
                false
            }
        }
    }

    /// The port stopped: its thread ended. A pending Save fails with nothing
    /// read after it, and the window lets go of the port, logging it once:
    /// the file is no longer saved or reloaded live, and a later Save is
    /// refused at once. With no port there is nothing to let go.
    fn writer_gone(&mut self) {
        if let Some(pending) = self.settings.take_save() {
            // Nobody else logs a writer that went away.
            tracing::warn!("settings not saved: the settings writer stopped");
            self.save_failed(
                &pending,
                WRITER_STOPPED.to_owned(),
                WRITER_STOPPED.to_owned(),
                None,
            );
        }
        if self.settings.drop_port() {
            tracing::warn!(
                "the settings writer stopped: settings will not be saved or reload live"
            );
        }
    }

    /// A Save that wrote nothing. `error` stays in the dialog that saved,
    /// which keeps its draft, and nothing applies. With that dialog gone
    /// (closed while saving, so its preview stayed) the window shows
    /// `notice` and applies `file`, the file as read after the failure, as a
    /// reload (so a reload or a zoom applied meanwhile is not undone, and a
    /// newer settings dialog rebases onto it). With no such read (the
    /// writer stopped) it puts back only what the Save changed, the reload
    /// way ([`SettingsState::without_save`](crate::settings_state::SettingsState::without_save)):
    /// each of the Save's keys goes back to its value in the last read of
    /// the file applied while the Save was pending, or with none to its
    /// value from before the Save. A menu choice of a key the Save
    /// did not name stays; one of the Save's own keys goes back with it. A
    /// newer settings dialog rebases onto the result. That keeps the file's
    /// error banner: a failed write does not make the file good. Either way the window goes back to the font size it had when
    /// the saving dialog opened, following the settings applied, unless it
    /// was zoomed since Save was pressed.
    fn save_failed(
        &mut self,
        pending: &PendingSave,
        error: String,
        notice: String,
        file: Option<Loaded>,
    ) {
        if let Some(Dialog::Settings(d)) = self.dialog.as_mut()
            && d.saving
        {
            d.saving = false;
            d.error = Some(error);
            return;
        }
        let zoomed_since = self.settings.zoomed_since(pending);
        let opened = if let Some(file) = file {
            // The size at opening follows the file like any window's would:
            // a zoomed one keeps its zoom.
            let opened = pending.opened_font_px_after(file.settings.font.size_px);
            self.apply_reload(file);
            opened
        } else {
            let restored = self.settings.without_save(pending);
            let opened = pending.opened_font_px_after(restored.font.size_px);
            let banner = self.settings.take_errors();
            self.on_settings_loaded(restored, &banner);
            self.settings.set_errors(banner);
            opened
        };
        // After the reload, whose own notice (errors, opacity) it replaces.
        self.show_notice(notice);
        if !zoomed_since
            && !matches!(self.dialog.as_ref(), Some(Dialog::Settings(_)))
            && self.settings.set_font_px(opened)
        {
            self.mark_font_changed();
        }
    }
}
