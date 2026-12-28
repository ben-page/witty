//! The menu's and the drag's choices of settings: a zoom, a tab style or position,
//! whether panels open for agents, and an activity panel's width, each set in
//! the window at once and queued for the file by catalogue key.

use witty_config::{AgentPanel, Settings, TabPosition, TabStyle, entry};

use super::{FONT_SIZE, PANEL_OPEN, PANEL_WIDTH, SettingsState, TAB_POSITION, TAB_STYLE};

/// Font size limits (as validated in the settings).
pub(super) const FONT_MIN: f32 = 4.0;
pub(super) const FONT_MAX: f32 = 200.0;

/// `px` limited to the valid font sizes, or `None` when it is already `current`.
pub(super) fn zoom_target(current: f32, px: f32) -> Option<f32> {
    let px = px.clamp(FONT_MIN, FONT_MAX);
    ((px - current).abs() > f32::EPSILON).then_some(px)
}

impl SettingsState {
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

    /// Save just the detected adapter's choice. Other agents share the default.
    pub(crate) fn set_panel_open(&mut self, panel: Option<&AgentPanel>, open: bool) {
        let key = if let Some(panel) = panel {
            panel.set_open(&mut self.shown_mut().activity_panel, open);
            panel.entry.key
        } else {
            self.shown_mut().activity_panel.open_for_agents = open;
            PANEL_OPEN
        };
        self.save_key(key, self.get());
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
}
