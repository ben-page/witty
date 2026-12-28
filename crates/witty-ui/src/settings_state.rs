//! The window's settings: the config file's values as last read, this
//! window's overrides of them (its zoom, a panel's width during a drag, the
//! settings dialog's preview),
//! the port to the file, the dialog's pending Save and the file's errors.
//!
//! Readers ask it for the value in effect ([`SettingsState::get`],
//! [`SettingsState::font_px`], [`SettingsState::tab_style`],
//! [`SettingsState::tab_position`]); nothing else keeps a copy. A menu's
//! tab choice is set in the file's values, as the panel's open state is,
//! until the file has it: the dialog, a preview and Cancel all see it. A
//! read of the file goes in through [`SettingsState::reload`], which keeps
//! a value whose write is pending. A change of the values in effect returns a
//! [`Shown`]; what it sets off in the window (the renderer, the bindings,
//! the chrome) is `app/settings_dialog.rs`'s. Menu and drag choices are saved
//! by catalogue key.
//!
//! `file_error` is one error of the file's last load with its key
//! ([`SettingsFileError`]).
//!
//! Two children hold `impl SettingsState` blocks, so its fields stay private:
//! `choices` is the menu's and the drag's choices (and the zoom), `save` the
//! dialog's pending Save with [`PendingSave`].

use witty_config::{FileRead, RepoMarker, Settings, TabPosition, TabStyle};

use crate::settings_port::SettingsPort;

mod choices;
mod file_error;
mod save;

pub use file_error::SettingsFileError;
pub(crate) use file_error::has_error_in;
pub(crate) use save::PendingSave;

/// The catalogue keys the window saves from a menu or a drag. A reload
/// keeps the window's value of one whose write is pending.
const FONT_SIZE: &str = "font.size_px";
const TAB_STYLE: &str = "tabs.style";
const TAB_POSITION: &str = "tabs.position";
const PANEL_WIDTH: &str = "activity_panel.width_px";
const PANEL_OPEN: &str = "activity_panel.open_for_agents";

/// The font size to show after the config file's `size_px` went from
/// `loaded_before` to `loaded_now`: a window that is not zoomed follows the file,
/// a zoomed one keeps its own size.
///
/// "Not zoomed" is `current == loaded_before` within `f32::EPSILON`. That is safe
/// because the sizes are exact: a window that follows the file copies the value
/// (`font_px = loaded`), and zoom moves in whole steps from it. A step sequence that
/// returns to the loaded value only inexactly (a fractional size) reads as zoomed,
/// which keeps the window's size: the harmless direction.
pub(crate) fn next_font_px(current: f32, loaded_before: f32, loaded_now: f32) -> f32 {
    if (current - loaded_before).abs() <= f32::EPSILON {
        loaded_now
    } else {
        current
    }
}

/// The reloaded settings to keep: a value whose write is `pending` keeps
/// what the window had (`old`), because the file holds an older choice than
/// the one on screen. Edits made by hand while nothing is pending pass
/// through.
fn hold_pending(mut new: Settings, old: &Settings, pending: impl Fn(&str) -> bool) -> Settings {
    if pending(FONT_SIZE) {
        new.font.size_px = old.font.size_px;
    }
    if pending(TAB_STYLE) {
        new.tabs.style = old.tabs.style;
    }
    if pending(TAB_POSITION) {
        new.tabs.position = old.tabs.position;
    }
    if pending(PANEL_WIDTH) {
        new.activity_panel.width_px = old.activity_panel.width_px;
    }
    for panel in witty_config::AGENT_PANELS {
        if pending(panel.entry.key) {
            panel.copy_choice(&old.activity_panel, &mut new.activity_panel);
        }
    }
    if pending(PANEL_OPEN) {
        new.activity_panel.open_for_agents = old.activity_panel.open_for_agents;
    }
    new
}

/// What a change of the values in effect left for the window to carry out.
#[must_use]
pub(crate) struct Shown {
    /// The settings in effect before the change.
    pub(crate) before: Settings,
    /// Whether the window's font size changed on the way.
    pub(crate) font_px: bool,
}

/// The settings dialog's preview of its draft.
pub(crate) struct Preview {
    /// The draft, as far as its entries preview.
    pub(crate) settings: Settings,
    /// The font size the window shows with it: the draft's, or with none
    /// the size the window had when the dialog opened.
    pub(crate) font_px: f32,
}

/// The window's settings and its overrides of them (see the module docs).
pub(crate) struct SettingsState {
    /// The config file's values as last read, as the window keeps them: a
    /// value whose write is pending keeps the window's, and the window's
    /// own choices it saves (a menu's tab style and position, whether panels
    /// open for agents, a panel's width) are set here before the file has them. After a settings
    /// dialog closed with its preview kept (its Save pending or answered),
    /// that preview.
    file: Settings,
    /// The settings dialog's preview, shown instead of `file` while the
    /// dialog is open; `None` until it first previews.
    preview: Option<Settings>,
    /// This window's font size: the file's, or its own zoom.
    font_px: f32,
    /// The settings file's thread, as the window reaches it: saves, reads
    /// and the watch that reloads it live; `None` once the port's thread
    /// ended and the window let it go ([`Self::drop_port`]).
    port: Option<Box<dyn SettingsPort>>,
    /// The settings dialog's Save, until the file answers it.
    pending_save: Option<PendingSave>,
    /// The last load's errors (at start or on a reload), until a reload has
    /// none; the settings dialog lists them above its pages.
    errors: Vec<SettingsFileError>,
}

impl SettingsState {
    /// The settings `file` loaded at start, saved and read through `port`.
    pub(crate) fn new(file: Settings, port: Box<dyn SettingsPort>) -> Self {
        Self {
            font_px: file.font.size_px,
            file,
            preview: None,
            port: Some(port),
            pending_save: None,
            errors: Vec::new(),
        }
    }

    /// The settings in effect: the dialog's preview while it shows one,
    /// else the file's values as the window keeps them. The window's own
    /// font size is [`Self::font_px`]; its tab bar is `get().tabs` (see
    /// [`Self::tab_style`], [`Self::tab_position`] and
    /// [`Self::tab_repo_marker`]).
    pub(crate) fn get(&self) -> &Settings {
        self.preview.as_ref().unwrap_or(&self.file)
    }

    /// The settings in effect, for a test to set up.
    #[cfg(test)]
    pub(crate) fn get_mut(&mut self) -> &mut Settings {
        self.shown_mut()
    }

    fn shown_mut(&mut self) -> &mut Settings {
        match &mut self.preview {
            Some(p) => p,
            None => &mut self.file,
        }
    }

    /// The window's font size.
    pub(crate) fn font_px(&self) -> f32 {
        self.font_px
    }

    /// The window's tab style.
    pub(crate) fn tab_style(&self) -> TabStyle {
        self.get().tabs.style
    }

    /// How the window's tabs mark their repo.
    pub(crate) fn tab_repo_marker(&self) -> RepoMarker {
        self.get().tabs.repo_marker
    }

    /// The window's tab position.
    pub(crate) fn tab_position(&self) -> TabPosition {
        self.get().tabs.position
    }

    /// The last load's errors.
    pub(crate) fn errors(&self) -> &[SettingsFileError] {
        &self.errors
    }

    /// Sets the last load's errors (a load with errors, at start or on a
    /// reload, after [`Self::reload`] cleared them).
    pub(crate) fn set_errors(&mut self, errors: Vec<SettingsFileError>) {
        self.errors = errors;
    }

    /// Takes the last load's errors, leaving none.
    pub(crate) fn take_errors(&mut self) -> Vec<SettingsFileError> {
        std::mem::take(&mut self.errors)
    }

    /// Gives the window `port` (a test's new port after it let one go).
    #[cfg(test)]
    pub(crate) fn set_port(&mut self, port: Box<dyn SettingsPort>) {
        self.port = Some(port);
    }

    /// Whether the window still has its port (it lets it go when the port's
    /// thread ends).
    pub(crate) fn has_port(&self) -> bool {
        self.port.is_some()
    }

    /// The settings adapter until the window let it go.
    pub(crate) fn port(&self) -> Option<&dyn SettingsPort> {
        self.port.as_deref()
    }

    /// Passes the server's scan to the settings writer for the next reload.
    pub(crate) fn discover(&self, installed: witty_config::Installed) {
        if let Some(port) = &self.port {
            port.discover(installed);
        }
    }

    /// The next read of the file, if the port has one.
    pub(crate) fn try_read(&self) -> Option<FileRead> {
        self.port.as_ref().and_then(|p| p.try_read())
    }

    /// Whether the port's thread has ended (a window with no port has none
    /// to end).
    pub(crate) fn port_stopped(&self) -> bool {
        self.port.as_ref().is_some_and(|p| !p.is_running())
    }

    /// Lets go of the port; returns whether there was one.
    pub(crate) fn drop_port(&mut self) -> bool {
        self.port.take().is_some()
    }

    /// The write errors of the menu choices since the last call.
    pub(crate) fn take_write_errors(&self) -> Vec<witty_config::ConfigError> {
        self.port
            .as_ref()
            .map_or_else(Vec::new, |p| p.take_errors())
    }

    /// Follows the values in effect after they changed from `before`: a
    /// window that is not zoomed takes their font size. Returns whether the
    /// font size changed.
    fn follow(&mut self, before: &Settings) -> bool {
        let next = next_font_px(self.font_px, before.font.size_px, self.get().font.size_px);
        self.set_font_px(next)
    }

    /// One good read of the file. A value whose write is pending keeps the
    /// window's (a menu's tab choice included), as does the panel's width
    /// while its edge is `dragging`. While a Save is pending, it notes the
    /// read ([`Self::without_save`]), and once its dialog closed with the
    /// preview kept, each of the Save's keys keeps the window's value: the
    /// read was made before the Save's write. The result is
    /// the file's values from now on. With the settings dialog open,
    /// `preview` gets them (the draft's new base) and gives the preview to
    /// show over them; with none (it returns `None`), they are shown. The
    /// load's errors are cleared: a load with errors sets them after.
    pub(crate) fn reload(
        &mut self,
        new: Settings,
        dragging: bool,
        preview: impl FnOnce(&Settings) -> Option<Preview>,
    ) -> Shown {
        let port = self.port.as_deref();
        let pending =
            |key: &str| (dragging && key == PANEL_WIDTH) || port.is_some_and(|p| p.is_pending(key));
        // A copy only while a Save is pending: a reload is rare.
        let read = self.pending_save.as_ref().map(|_| new.clone());
        let mut held = hold_pending(new, &self.file, pending);
        if let (Some(save), Some(read)) = (&mut self.pending_save, read) {
            save.on_read(read, &mut held, &self.file);
        }
        let file_before = std::mem::replace(&mut self.file, held);
        let shown = if let Some(p) = preview(&self.file) {
            let before = self.preview.replace(p.settings).unwrap_or(file_before);
            self.shown(before, Some(p.font_px))
        } else {
            let before = self.preview.take().unwrap_or(file_before);
            self.shown(before, None)
        };
        self.errors.clear();
        shown
    }

    /// The values in effect changed from `before`: the window follows them
    /// ([`Self::follow`]), then shows `font_px` if given (the dialog's size).
    fn shown(&mut self, before: Settings, font_px: Option<f32>) -> Shown {
        let mut changed = self.follow(&before);
        if let Some(px) = font_px {
            changed |= self.set_font_px(px);
        }
        Shown {
            before,
            font_px: changed,
        }
    }

    /// Shows the settings dialog's preview over the file's values.
    pub(crate) fn show_preview(&mut self, p: Preview) -> Shown {
        let before = match self.preview.replace(p.settings) {
            Some(before) => before,
            None => self.file.clone(),
        };
        self.shown(before, Some(p.font_px))
    }

    /// The settings dialog closed unsaved: the file's values are shown
    /// again, and the window's font size goes back to `opened_font_px`, the
    /// size it had when the dialog opened.
    pub(crate) fn close_preview(&mut self, opened_font_px: f32) -> Shown {
        let before = match self.preview.take() {
            Some(before) => before,
            None => self.file.clone(),
        };
        self.shown(before, Some(opened_font_px))
    }

    /// The settings dialog closed with its preview kept (its Save is pending
    /// or answered): the preview stays, as the window's file values until
    /// the next read of the file; a pending Save's keys stay until its
    /// answer ([`Self::reload`]).
    pub(crate) fn keep_preview(&mut self) {
        if let Some(p) = self.preview.take() {
            self.file = p;
        }
        if let Some(save) = &mut self.pending_save {
            save.mark_kept();
        }
    }
}

#[cfg(test)]
mod tests;
