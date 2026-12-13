//! The settings dialog's state, and the one way settings reach the window.
//!
//! A file reload, a preview of the dialog's draft and Cancel each change the
//! settings in effect in
//! [`SettingsState`](crate::settings_state::SettingsState), and the window
//! carries the change out through [`ClientApp::settings_shown`], so the three
//! cannot drift apart. A Save's answer carries the file as read after the
//! write, which applies as a reload does, whether or not the dialog that saved is still
//! open; reloads and answers come on one channel in the order the file was
//! read ([`ClientApp::apply_file_reads`]). The dialog is drawn by [`draw`].
//!
//! The module `prompt` holds what the dialog says besides its settings: the
//! error banner and the "Discard changes?" question. `page` draws the right-hand
//! page of rows and `controls` one row's control.

use std::time::Duration;

use jetty_config::{Category, Entry, FileRead, Loaded, SaveOutcome, Settings, entry};
use jetty_protocol::{ClientMsg, LaunchPlace};
use jetty_render::FontFamilies;

use super::render_changes::RenderChanges;
use super::{ClientApp, Dialog, NewShortcuts, load_bindings, opacity_notice, toggle_only};
use crate::settings_dialog::draft::Draft;
use crate::settings_dialog::open_config::open_config_launch;
use crate::settings_dialog::search::search;
use crate::settings_state::{PendingSave, Preview, Shown, next_font_px};

mod controls;
mod draw;
mod page;
mod prompt;
#[cfg(test)]
mod tests;

pub(super) use draw::{SettingsOutcome, show_settings};

/// The error shown when no writer thread will answer a Save.
const WRITER_STOPPED: &str = "Settings not saved: the settings writer stopped";

/// How often a pending Save's answer is looked for when nothing else asks
/// for a frame (the writer wakes the window when it answers). A writer that
/// hangs keeps this 10 Hz repaint going, and every later Save disabled,
/// until it answers: the writer is serial, so no later Save could be
/// written first anyway.
const SAVE_BACKSTOP: Duration = Duration::from_millis(100);

/// The notice for Open config.toml with no live connection to the server,
/// which would start the editor's tab.
pub(super) const NOT_CONNECTED_FOR_CONFIG: &str =
    "Not connected to the server: config.toml was not opened.";

/// The open settings dialog.
pub(super) struct SettingsDialog {
    /// The edits, over the settings last loaded from the file.
    pub(super) draft: Draft,
    /// The window's font size when the dialog opened (it may be zoomed), which
    /// Cancel restores.
    pub(super) opened_font_px: f32,
    /// The page shown while the search box is empty.
    pub(super) category: Category,
    /// The search box's text.
    pub(super) query: String,
    /// The installed font families, filled once after opening (see
    /// `apply_render_changes`); empty until then.
    pub(super) fonts: FontFamilies,
    /// Whether this dialog's Save is the one pending: its reply closes the
    /// dialog, and its failure stays in it.
    pub(super) saving: bool,
    /// The last Save's error, shown in the dialog.
    pub(super) error: Option<String>,
    /// Asking whether to discard the edits.
    pub(super) confirm_discard: bool,
    /// The search result for `results_for`, recomputed only when the query
    /// changes.
    results: Vec<(Category, Vec<&'static Entry>)>,
    /// The query `results` is for.
    results_for: String,
}

impl SettingsDialog {
    /// A dialog with no edits, over `settings`, for a window showing
    /// `font_px`, on the Appearance page.
    pub(super) fn new(settings: Settings, font_px: f32) -> Self {
        Self {
            draft: Draft::new(settings),
            opened_font_px: font_px,
            category: Category::Appearance,
            query: String::new(),
            fonts: FontFamilies::default(),
            saving: false,
            error: None,
            confirm_discard: false,
            results: search(""),
            results_for: String::new(),
        }
    }

    /// The draft, as far as its entries preview, with the font size the
    /// window shows with it: the draft's, or with none the size the window
    /// had when the dialog opened (so a zoom survives a reverted edit).
    fn preview(&self) -> Preview {
        let settings = self.draft.preview();
        let font_px = if entry("font.size_px").is_some_and(|e| self.draft.is_changed(e)) {
            settings.font.size_px
        } else {
            self.opened_font_px
        };
        Preview { settings, font_px }
    }

    /// The entries matching the search box, by category; recomputed only
    /// when the query changed since the last call.
    fn results(&mut self) -> &[(Category, Vec<&'static Entry>)] {
        if self.results_for != self.query {
            self.results = search(&self.query);
            self.results_for.clone_from(&self.query);
        }
        &self.results
    }
}

impl ClientApp {
    /// File › Settings…: opens the settings dialog over the settings the
    /// window shows, unless a dialog is open already. The font list is
    /// read once, by the next `apply_render_changes`.
    pub(super) fn open_settings(&mut self) {
        if self.dialog.is_open() {
            return;
        }
        let d = Dialog::Settings(Box::new(SettingsDialog::new(
            self.settings.get().clone(),
            self.settings.font_px(),
        )));
        if self.open_dialog(d) {
            self.want_font_list();
        }
    }

    /// Shows the open settings dialog for one frame and carries out what the
    /// user did: an edit previews; Save writes the draft; Cancel puts the
    /// window back and closes, asking first when there are edits.
    pub(super) fn show_settings_dialog(&mut self) {
        if self.apply_file_reads() {
            return;
        }
        // Any Save of this window, not only this dialog's: one is answered
        // at a time.
        let save_pending = self.settings.is_saving();
        let Some(Dialog::Settings(d)) = self.dialog.as_mut() else {
            return;
        };
        let outcome = show_settings(
            &self.ctx,
            d,
            save_pending,
            &self.settings.get().profiles,
            &self.chrome,
            self.settings.errors(),
        );
        match outcome {
            SettingsOutcome::Changed => self.preview_settings(),
            SettingsOutcome::Save => self.save_settings(),
            // While its own Save is pending the edits are being saved, not
            // lost: nothing to ask.
            SettingsOutcome::Cancel if d.draft.is_dirty() && !d.saving => {
                d.confirm_discard = true;
            }
            // Closing unsaved puts the window back (`close_dialog`'s duty),
            // unless its Save is pending: the answer applies what was sent
            // (`apply_file_reads`).
            SettingsOutcome::Cancel | SettingsOutcome::Discard => self.close_dialog(),
            // A new tab runs the editor; the dialog stays open.
            SettingsOutcome::OpenConfig if !self.is_live() => {
                self.show_notice(NOT_CONNECTED_FOR_CONFIG);
            }
            SettingsOutcome::OpenConfig => match open_config_launch(&self.settings_path) {
                Ok(spec) => self.send(ClientMsg::Launch {
                    spec,
                    place: LaunchPlace::NewTab,
                }),
                Err(e) => self.show_notice(format!("Not opened: {e}")),
            },
            SettingsOutcome::Open => {}
        }
    }

    /// Save: hands the draft to the writer thread. An empty draft closes
    /// without writing. Does nothing while a Save is pending (its button is
    /// disabled then): the window waits for one answer at a time.
    fn save_settings(&mut self) {
        if self.settings.is_saving() {
            return;
        }
        let Some(Dialog::Settings(d)) = self.dialog.as_mut() else {
            return;
        };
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
    pub(super) fn apply_file_reads(&mut self) -> bool {
        let mut closed = false;
        // Asked before the reads are taken: a thread that had ended by now
        // sent every read it will, so none is left behind when it is let go.
        let gone = self.settings.port_stopped();
        loop {
            match self.settings.try_read() {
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
    /// each of the Save's keys goes back to its value from before the Save,
    /// unless a read of the file applied while the Save was pending (the
    /// window then shows the file already). A menu choice of a key the Save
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
            self.on_settings_loaded(restored);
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

    /// Carries out a change of the settings in effect, from `shown.before`
    /// to what [`SettingsState::get`](crate::settings_state::SettingsState::get)
    /// gives now: colours, font (a zoomed window keeps its size; the font
    /// size is `shown.font_px`), ligatures, emoji, cursor, opacity, the
    /// unfocused panes' dim, shortcuts, profiles, the activity panel and
    /// the chrome. Touches no channel and no writer.
    pub(super) fn settings_shown(&mut self, shown: Shown) {
        let Shown {
            before: old,
            font_px,
        } = shown;
        let (old, new) = (&old, self.settings.get());
        let colors = new.colors != old.colors;
        // Family, size or fallbacks: `set_font` applies all three; the size
        // is the window's own. Ligatures alone need no new font:
        // `set_ligatures` applies them.
        let mut same_size = new.font.clone();
        same_size.size_px = old.font.size_px;
        same_size.ligatures = old.font.ligatures;
        let opacity = new.window.opacity;
        let opacity_changed = opacity.to_bits() != old.window.opacity.to_bits();
        let changes = RenderChanges {
            colors,
            font: same_size != old.font || font_px,
            ligatures: new.font.ligatures != old.font.ligatures,
            emoji: new.emoji_font != old.emoji_font,
            cursor: new.cursor != old.cursor,
            dim: new.panes != old.panes,
            opacity: opacity_changed,
            font_list: false,
        };
        self.bindings = load_bindings(new);
        self.toggle_only = toggle_only(&self.bindings);
        self.new_shortcuts = NewShortcuts::new(&self.bindings);
        if let Some(ov) = &mut self.overview {
            ov.set_bindings(&self.bindings, self.jetty_mode);
        }
        self.profiles.reload(new);
        if new.activity_panel != old.activity_panel {
            self.mirror.invalidate_layout();
        }
        self.mark_render_changes(&changes);
        if opacity_changed && let Some(text) = opacity_notice(self.transparent, opacity) {
            self.show_notice(text);
        }
        if colors {
            self.chrome = crate::chrome::chrome_colors(&self.settings.get().colors);
            crate::chrome::apply_style(&self.ctx, &self.chrome);
            self.refresh_tab_decos();
        }
    }

    /// One good reload of the config file, through
    /// [`SettingsState::reload`](crate::settings_state::SettingsState::reload):
    /// a value with a save pending keeps what the window shows. With the
    /// settings dialog open, the held result becomes the draft's new base
    /// and the draft's preview is shown; otherwise the held result is.
    pub(super) fn on_settings_loaded(&mut self, new: Settings) {
        let dragging = self.pointer.panel_drag().is_some();
        let dialog = &mut self.dialog;
        let shown = self.settings.reload(new, dragging, |held| {
            let Some(Dialog::Settings(d)) = dialog.as_mut() else {
                return None;
            };
            // The size the window had at opening follows the file like any
            // window's would: a zoomed one keeps its zoom.
            d.opened_font_px = next_font_px(
                d.opened_font_px,
                d.draft.base().font.size_px,
                held.font.size_px,
            );
            d.draft.rebase(held.clone());
            // A failed Save's error is as stale as the banner.
            d.error = None;
            Some(d.preview())
        });
        self.settings_shown(shown);
        tracing::info!("settings reloaded");
    }

    /// Shows the open dialog's draft, as far as its entries preview. The
    /// window shows the draft's font size, or with none the size it had when
    /// the dialog opened (so a zoom survives a reverted edit). Does nothing
    /// with no dialog open.
    pub(super) fn preview_settings(&mut self) {
        let Some(Dialog::Settings(d)) = self.dialog.as_ref() else {
            return;
        };
        let shown = self.settings.show_preview(d.preview());
        self.settings_shown(shown);
    }

    /// Puts the window back as it was when the dialog opened: the file's
    /// values (the draft's base), and the font size the window had then.
    pub(super) fn restore_settings(&mut self) {
        let Some(Dialog::Settings(d)) = self.dialog.as_ref() else {
            return;
        };
        let shown = self.settings.close_preview(d.opened_font_px);
        self.settings_shown(shown);
    }
}
