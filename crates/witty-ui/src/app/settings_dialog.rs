//! The `login` module manages the optional desktop startup entry.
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
//! The module `prompt` holds what the dialog says besides its settings: the error banner and the "Discard changes?"
//! question. `save` is the Save path: the writer's answers and a failed Save. `page` draws the right-hand page of
//! rows, `controls` one row's control, `numbers` its number controls, `drop_down` the drop-down of names, `editors`
//! the text fields kept as typed, with their messages, `shortcuts_page` the Shortcuts page, `recorder` the recording
//! of a shortcut from the keyboard: the recorder, its chord button and the question asked under a row, `menu_keys`
//! the Menu shortcut keys row's own rule, `profiles_page` the Profiles page: the list, and a profile's own page,
//! `profile_page` that page's fields, `profile_rows` what the dialog holds for the profile rows (forgotten with a
//! row, the problem that holds Save back, the re-check of the texts, the rebase onto a reload), and `row_look` the
//! dot and label column the pages' rows share.

use std::rc::Rc;

use witty_config::{Category, Entry, Settings, entry};
use witty_protocol::{ClientMsg, LaunchPlace};
use witty_render::FontFamilies;

use super::render_changes::RenderChanges;
use super::{ClientApp, Dialog, NewShortcuts, load_bindings, opacity_notice, toggle_only};
use crate::settings_dialog::draft::Draft;
use crate::settings_dialog::field_text::FieldTexts;
use crate::settings_dialog::locked::LockedBy;
use crate::settings_dialog::open_config::open_config_launch;
use crate::settings_dialog::profile_fields::ProfileFields;
use crate::settings_dialog::profiles::RowId;
use crate::settings_dialog::search::search;
use crate::settings_dialog::shortcuts::ShortcutQuestion;
use crate::settings_dialog::snapshot::{DraftSnapshot, SnapshotCache};
use crate::settings_state::{Preview, SettingsFileError, Shown, next_font_px};
use recorder::ChordRecorder;

mod controls;
mod draw;
mod drop_down;
mod editors;
mod login;
mod menu_keys;
mod numbers;
mod page;
mod profile_page;
mod profile_rows;
mod profiles_page;
mod prompt;
mod recorder;
mod row_look;
mod save;
mod shortcuts_page;
#[cfg(test)]
mod tests;

pub(super) use draw::{SettingsOutcome, show_settings};

/// The notice for Open config.toml with no live connection to the server,
/// which would start the editor's tab.
pub(super) const NOT_CONNECTED_FOR_CONFIG: &str =
    "Not connected to the server: config.toml was not opened.";

/// The open settings dialog.
pub(super) struct SettingsDialog {
    login: login::Login,
    /// The edits, over the settings last loaded from the file.
    pub(super) draft: Draft,
    /// What the pages last read from `draft` ([`Self::snapshot`]).
    snapshots: SnapshotCache,
    /// The window's font size when the dialog opened (it may be zoomed), which
    /// Cancel restores.
    pub(super) opened_font_px: f32,
    /// The page shown while the search box is empty.
    pub(super) category: Category,
    /// The profile whose page the Profiles page shows instead of the list;
    /// cleared by a category pick, a search, `‹ Profiles` and a reload that
    /// removes its row.
    pub(super) profile_page: Option<RowId>,
    /// The profiles' typed fields, by row.
    pub(super) profile_fields: ProfileFields,
    /// The search box's text.
    pub(super) query: String,
    /// The Shortcuts page's filter text.
    pub(super) shortcut_filter: String,
    /// The shortcut row recording a press, if any.
    pub(super) recorder: ChordRecorder,
    /// The question open under a row: a recorded chord another holds, or
    /// menu chord modifiers that would make shortcuts menu chords. Set
    /// through [`Self::ask`], read through [`Self::open_question`], closed
    /// through [`Self::take_question`]: only this file writes it.
    question: Option<ShortcutQuestion>,
    /// The draft's revision when `question` was asked.
    question_revision: u64,
    /// The draft's revision when the profile fields with a problem were last
    /// checked again ([`Self::recheck_profile_fields`]).
    fields_checked_at: u64,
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
    /// The text fields' texts as typed, and their problems.
    pub(super) fields: FieldTexts,
    /// The user's login shell, which a blank Shell runs; named in the Shell
    /// row's placeholder.
    pub(super) login_shell: Option<String>,
    /// The search result for `results_for`, recomputed only when the query
    /// changes.
    results: Vec<(Category, Vec<&'static Entry>)>,
    /// The query `results` is for.
    results_for: String,
    /// The text field (a number being typed is one) that had the keyboard
    /// focus when the last frame ended: it takes the next frame's Escape,
    /// which egui lets go of the focus for before the dialog is drawn.
    pub(super) text_focus: Option<egui::Id>,
}

impl SettingsDialog {
    /// A dialog with no edits, over `settings`, for a window showing
    /// `font_px`, on the Appearance page.
    pub(super) fn new(settings: Settings, font_px: f32) -> Self {
        Self {
            login: login::Login::default(),
            draft: Draft::new(settings),
            snapshots: SnapshotCache::default(),
            opened_font_px: font_px,
            category: Category::Appearance,
            profile_page: None,
            profile_fields: ProfileFields::default(),
            query: String::new(),
            shortcut_filter: String::new(),
            recorder: ChordRecorder::default(),
            question: None,
            question_revision: 0,
            fields_checked_at: 0,
            fonts: FontFamilies::default(),
            saving: false,
            error: None,
            confirm_discard: false,
            fields: FieldTexts::default(),
            login_shell: None,
            results: search(""),
            results_for: String::new(),
            text_focus: None,
        }
    }

    /// What the pages read from the draft as it is now, built again only
    /// when the draft changed. A page takes it once, at its start, and what
    /// the user did in the frame is checked against it: the draft as drawn.
    pub(super) fn snapshot(&mut self) -> Rc<DraftSnapshot> {
        self.snapshots.get(&self.draft)
    }

    /// Opens `q` under its row, asked of the draft as it is now.
    pub(super) fn ask(&mut self, q: ShortcutQuestion) {
        self.question = Some(q);
        self.question_revision = self.draft.revision();
    }

    /// Closes the open question, returning it (to answer it).
    pub(super) fn take_question(&mut self) -> Option<ShortcutQuestion> {
        self.question.take()
    }

    /// The open question, closed first if the draft changed since it was
    /// asked (an edit, a reload's rebase): it may name a stale holder.
    pub(super) fn open_question(&mut self) -> Option<&ShortcutQuestion> {
        if self.question_revision != self.draft.revision() {
            self.question = None;
        }
        self.question.as_ref()
    }

    /// A search hides the selected category until the query clears.
    fn showing_profiles(&self) -> bool {
        self.category == Category::Profiles && self.query.trim().is_empty()
    }

    /// Shows the page `c`: the search clears, and a profile's page closes.
    pub(super) fn show_page(&mut self, c: Category) {
        self.category = c;
        self.query.clear();
        self.profile_page = None;
    }

    /// Whether a shortcut row is recording: the window then sends no
    /// clipboard request for a press, which the row records instead.
    pub(super) fn is_recording(&self) -> bool {
        self.recorder.recording().is_some()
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
        let mut d = SettingsDialog::new(self.settings.get().clone(), self.settings.font_px());
        d.login_shell.clone_from(&self.login_shell);
        d.login.request(self.settings.port(), None);
        if self.open_dialog(Dialog::Settings(Box::new(d))) {
            self.want_font_list();
        }
    }

    /// Gives the open settings dialog `fonts` as its font list (the window
    /// reads it from its renderer once the dialog opens,
    /// `apply_render_changes`). True when a settings dialog is open and took
    /// them.
    pub(super) fn give_font_families(&mut self, fonts: FontFamilies) -> bool {
        if let Some(Dialog::Settings(d)) = self.dialog.as_mut() {
            d.fonts = fonts;
            true
        } else {
            false
        }
    }

    /// Shows the open settings dialog for one frame and carries out what the
    /// user did: an edit previews; Save writes the draft; Cancel puts the
    /// window back and closes, asking first when there are edits or a text
    /// field has a problem.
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
        d.login.poll(&self.ctx);
        let was_showing_profiles = d.showing_profiles();
        let outcome = show_settings(
            &self.ctx,
            d,
            save_pending,
            &self.chrome,
            self.settings.errors(),
        );
        if let Some(enabled) = d.login.change.take() {
            d.login.request(self.settings.port(), Some(enabled));
        }
        let opened_profiles = !was_showing_profiles && d.showing_profiles();
        match outcome {
            SettingsOutcome::Changed => self.preview_settings(),
            SettingsOutcome::Save => self.save_settings(),
            // While its own Save is pending the edits are being saved, not
            // lost: nothing to ask. A text with a problem is not in the
            // draft, but closing would lose it too.
            SettingsOutcome::Cancel
                if (d.draft.is_dirty() || d.field_problem().is_some()) && !d.saving =>
            {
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
        if opened_profiles {
            self.send(ClientMsg::RescanInstalled);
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
        if old.profiles != new.profiles {
            self.raise.follow_theme(&self.ctx, new);
        }
        let colors = new.colors != old.colors;
        if colors || new.tabs.show_agent_branches != old.tabs.show_agent_branches {
            self.mirror.refresh_tab_decos(new);
        }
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
            ov.set_bindings(&self.bindings, self.witty_mode);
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
        }
    }

    /// One reload of the config file, through
    /// [`SettingsState::reload`](crate::settings_state::SettingsState::reload):
    /// a value with a save pending keeps what the window shows. With the
    /// settings dialog open, the held result becomes the draft's new base and
    /// the draft's preview is shown; otherwise the held result is. `errors` are
    /// the read's: one in `[keys]`, `[[profiles]]` or `[menus]` undoes the
    /// draft's edits of the rows it makes read-only ([`Draft::rebase`]). The
    /// caller keeps them for the banner.
    pub(super) fn on_settings_loaded(&mut self, new: Settings, errors: &[SettingsFileError]) {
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
            d.rebase(held.clone(), LockedBy::of(errors));
            // A failed Save's error is as stale as the banner.
            d.error = None;
            Some(d.preview())
        });
        self.settings_shown(shown);
        if !self.settings.get().workspaces.auto_per_repo {
            self.toasts.withdraw_offer();
        }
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
