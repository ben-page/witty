//! Menu-chosen settings: the font size (zoom, per window and never saved on its own), the tab
//! style and the tab position, applied at once; the tab settings and Save Font Size as Default
//! are queued for the config file. The values are
//! [`WindowSettings`](crate::window_settings::WindowSettings)'s.

use jetty_config::{TabPosition, TabStyle};

use super::ClientApp;

impl ClientApp {
    /// Zooms this window only (clamped); nothing is saved (see [`Self::save_font_size`]).
    pub(super) fn set_font_px(&mut self, px: f32) {
        if self.settings.zoom(px) {
            self.render_changes.font = true;
        }
    }

    /// Font Reset: back to the size last loaded from the config file.
    pub(super) fn reset_font_px(&mut self) {
        self.set_font_px(self.settings.get().font.size_px);
    }

    /// "Save Font Size as Default": writes this window's size to `font.size_px`.
    pub(super) fn save_font_size(&self) {
        self.settings.save_font_size();
    }

    pub(super) fn set_tab_style(&mut self, style: TabStyle) {
        self.settings.choose_tab_style(style);
    }

    pub(super) fn set_tab_position(&mut self, position: TabPosition) {
        self.settings.choose_tab_position(position);
    }
}
