//! The window's settings: the config file's values as last read, this
//! window's overrides of them (its zoom, a panel's width during a drag, the
//! settings dialog's preview),
//! the port to the file, the dialog's pending Save and the file's errors.
//!
//! Readers ask it for the value in effect ([`WindowSettings::get`],
//! [`WindowSettings::font_px`], [`WindowSettings::tab_style`],
//! [`WindowSettings::tab_position`]); nothing else keeps a copy. A menu's
//! tab choice is set in the file's values, as the panel's open state is,
//! until the file has it: the dialog, a preview and Cancel all see it. A
//! read of the file goes in through [`WindowSettings::reload`], which keeps
//! a value whose write is pending. A change of the values in effect returns a
//! [`Shown`]; what it sets off in the window (the renderer, the bindings,
//! the chrome) is `app/settings_dialog.rs`'s. Menu and drag choices are saved
//! by catalogue key.

use jetty_config::{FileRead, SettingEdit, Settings, TabPosition, TabStyle, entry};

use crate::settings_port::SettingsPort;

/// Font size limits (as validated in the settings).
const FONT_MIN: f32 = 4.0;
const FONT_MAX: f32 = 200.0;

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

/// `px` limited to the valid font sizes, or `None` when it is already `current`.
fn zoom_target(current: f32, px: f32) -> Option<f32> {
    let px = px.clamp(FONT_MIN, FONT_MAX);
    ((px - current).abs() > f32::EPSILON).then_some(px)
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

/// A Save the file has not answered yet. The window holds it, not the
/// dialog, so it applies whatever becomes of the dialog that saved; the
/// answer comes with the file's reads ([`FileRead::Saved`]).
pub(crate) struct PendingSave {
    /// The edits the Save handed to the file: the keys a failure with no
    /// file read after it (the writer stopped) puts back
    /// ([`WindowSettings::without_save`]).
    edits: Vec<SettingEdit>,
    /// The saving dialog's base, the settings from before the Save: the
    /// values its keys go back to.
    base: Settings,
    /// Whether a read of the file applied while the Save was pending
    /// ([`WindowSettings::reload`]): the window then shows the file, which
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
    /// The font size the saving dialog opened with, following the file's
    /// size from the base's to `loaded_now` as any window's would (a zoomed
    /// one keeps its zoom).
    pub(crate) fn opened_font_px_after(&self, loaded_now: f32) -> f32 {
        next_font_px(self.opened_font_px, self.base.font.size_px, loaded_now)
    }
}

/// The window's settings and its overrides of them (see the module docs).
pub(crate) struct WindowSettings {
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
    errors: Vec<String>,
}

impl WindowSettings {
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
    /// [`Self::tab_style`] and [`Self::tab_position`]).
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

    /// The window's tab position.
    pub(crate) fn tab_position(&self) -> TabPosition {
        self.get().tabs.position
    }

    /// The last load's errors.
    pub(crate) fn errors(&self) -> &[String] {
        &self.errors
    }

    /// Sets the last load's errors (a load with errors, at start or on a
    /// reload, after [`Self::reload`] cleared them).
    pub(crate) fn set_errors(&mut self, errors: Vec<String>) {
        self.errors = errors;
    }

    /// Takes the last load's errors, leaving none.
    pub(crate) fn take_errors(&mut self) -> Vec<String> {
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

    /// The port, until the window let it go: for a test to reach its fake.
    #[cfg(test)]
    pub(crate) fn port(&self) -> Option<&dyn SettingsPort> {
        self.port.as_deref()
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
    pub(crate) fn take_write_errors(&self) -> Vec<jetty_config::ConfigError> {
        self.port
            .as_ref()
            .map_or_else(Vec::new, |p| p.take_errors())
    }

    /// Queues the value `key` has in `s` for the file, by its catalogue
    /// entry; nothing happens without a port.
    fn save_key(&self, key: &'static str, s: &Settings) {
        if let (Some(p), Some(e)) = (&self.port, entry(key)) {
            p.save(vec![e.edit(&e.read(s))]);
        }
    }

    /// Zooms this window to `px` (clamped); nothing is saved (see
    /// [`Self::save_font_size`]). Returns whether the size changed.
    pub(crate) fn zoom(&mut self, px: f32) -> bool {
        match zoom_target(self.font_px, px) {
            Some(px) => {
                self.font_px = px;
                true
            }
            None => false,
        }
    }

    /// Sets the window's font size as it is; returns whether it changed.
    pub(crate) fn set_font_px(&mut self, px: f32) -> bool {
        let changed = px.to_bits() != self.font_px.to_bits();
        self.font_px = px;
        changed
    }

    /// "Save Font Size as Default": queues this window's size as
    /// `font.size_px`.
    ///
    /// The file's size as last read is deliberately left alone: the file's
    /// next reload sets it. Were it set here and the write to fail, the next
    /// unrelated reload would see this window as not zoomed and resize it to
    /// the old file value. Until the reload, [`Self::reload`] keeps the older
    /// file value out; after it, the window's size equals the file's.
    pub(crate) fn save_font_size(&self) {
        let mut s = self.get().clone();
        s.font.size_px = self.font_px;
        self.save_key(FONT_SIZE, &s);
    }

    /// A menu's tab style: set in the file's values at once, as the panel's
    /// open state is, and queued for the file.
    pub(crate) fn choose_tab_style(&mut self, style: TabStyle) {
        if style != self.tab_style() {
            self.shown_mut().tabs.style = style;
            self.save_key(TAB_STYLE, self.get());
        }
    }

    /// A menu's tab position: set in the file's values at once, as the
    /// panel's open state is, and queued for the file.
    pub(crate) fn choose_tab_position(&mut self, position: TabPosition) {
        if position != self.tab_position() {
            self.shown_mut().tabs.position = position;
            self.save_key(TAB_POSITION, self.get());
        }
    }

    /// The user opened or closed an agent's panel: the choice for every
    /// agent terminal, set at once and queued for the file.
    pub(crate) fn set_panel_open_for_agents(&mut self, open: bool) {
        self.shown_mut().activity_panel.open_for_agents = open;
        self.save_key(PANEL_OPEN, self.get());
    }

    /// The activity panel's width during a drag of its edge: shown at once,
    /// saved when the drag ends ([`Self::end_panel_drag`]); a reload during
    /// the drag keeps it. Returns whether it changed.
    pub(crate) fn drag_panel_width(&mut self, width: f32) -> bool {
        let ap = &mut self.shown_mut().activity_panel;
        let changed = (width - ap.width_px).abs() > f32::EPSILON;
        if changed {
            ap.width_px = width;
        }
        changed
    }

    /// A panel drag that started at width `start` ended: a width that moved
    /// is queued for the file.
    pub(crate) fn end_panel_drag(&self, start: f32) {
        if (self.get().activity_panel.width_px - start).abs() > f32::EPSILON {
            self.save_key(PANEL_WIDTH, self.get());
        }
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
    /// while its edge is `dragging`. A pending Save notes that a read
    /// applied ([`Self::without_save`]). The result is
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
        let held = hold_pending(new, &self.file, pending);
        if let Some(save) = &mut self.pending_save {
            save.read_applied = true;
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
    /// the next read of the file.
    pub(crate) fn keep_preview(&mut self) {
        if let Some(p) = self.preview.take() {
            self.file = p;
        }
    }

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
    /// with each key the Save named set back to its base's value. When a
    /// read of the file applied while the Save was pending, the window
    /// already shows the file, and nothing is set back. A menu choice of a key
    /// the Save did not name stays; a choice of one of its keys goes back to
    /// the base's value with it.
    pub(crate) fn without_save(&self, save: &PendingSave) -> Settings {
        let mut s = self.file.clone();
        if !save.read_applied {
            for e in save.edits.iter().filter_map(|edit| entry(edit.key)) {
                e.write(&mut s, &e.read(&save.base));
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

#[cfg(test)]
mod tests;
