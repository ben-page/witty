//! What the renderer must pick up the next time it is locked
//! ([`RenderChanges`]): marked through the methods here, taken whole by the
//! paint step, which applies them ([`ClientApp::apply_render_changes`]).

use witty_render::RenderResources;

use super::{ClientApp, Dialog};

/// What the renderer must pick up the next time it is locked.
// Independent dirty flags, one per renderer setter; a state machine would not model them.
#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
pub(super) struct RenderChanges {
    pub(super) colors: bool,
    pub(super) font: bool,
    pub(super) emoji: bool,
    pub(super) cursor: bool,
    pub(super) opacity: bool,
    /// `[panes] unfocused_dim`.
    pub(super) dim: bool,
    pub(super) ligatures: bool,
    /// The open settings dialog wants the installed font families.
    pub(super) font_list: bool,
}

impl ClientApp {
    /// The font must be set again: its size (zoom, the scale) or the font
    /// itself changed.
    pub(super) fn mark_font_changed(&mut self) {
        self.render_changes.font = true;
    }

    /// The settings dialog just opened: it wants the installed font
    /// families, read once by the next paint step.
    pub(super) fn want_font_list(&mut self) {
        self.render_changes.font_list = true;
    }

    /// Adds `more` to what the renderer picks up next.
    pub(super) fn mark_render_changes(&mut self, more: &RenderChanges) {
        let c = &mut self.render_changes;
        c.colors |= more.colors;
        c.font |= more.font;
        c.emoji |= more.emoji;
        c.cursor |= more.cursor;
        c.opacity |= more.opacity;
        c.dim |= more.dim;
        c.ligatures |= more.ligatures;
        c.font_list |= more.font_list;
    }

    /// What the renderer picks up now; nothing is left marked.
    pub(super) fn take_render_changes(&mut self) -> RenderChanges {
        std::mem::take(&mut self.render_changes)
    }

    /// Applies color, font, emoji font, cursor style, opacity, unfocused dim, ligature and scale changes to the
    /// renderer, and gives a newly opened settings dialog the installed font families.
    pub(super) fn apply_render_changes(&mut self, rs: &egui_wgpu::RenderState) {
        let changes = self.take_render_changes();
        // Before the early return: opening the dialog changes nothing else.
        let font_list =
            changes.font_list && matches!(self.dialog.as_ref(), Some(Dialog::Settings(_)));
        if !changes.colors
            && !changes.font
            && !changes.emoji
            && !changes.cursor
            && !changes.opacity
            && !changes.dim
            && !changes.ligatures
            && !font_list
        {
            return;
        }
        let mut renderer = rs.renderer.write();
        let Some(res) = renderer.callback_resources.get_mut::<RenderResources>() else {
            return;
        };
        if changes.colors {
            let colors = &self.settings.get().colors;
            res.shared.set_colors(colors);
            let (hover, armed) = crate::chrome::link_colors(&self.chrome, colors.background);
            res.shared.set_link_colors(hover, armed);
        }
        if changes.emoji {
            res.shared.set_emoji_font(&self.settings.get().emoji_font);
        }
        if changes.cursor {
            res.shared
                .set_cursor_style(self.settings.get().cursor.style);
        }
        if changes.opacity {
            res.shared.set_opacity(self.window_opacity());
        }
        if changes.dim {
            res.shared
                .set_unfocused_dim(self.settings.get().panes.unfocused_dim);
        }
        if changes.ligatures {
            res.shared.set_ligatures(self.settings.get().font.ligatures);
        }
        if changes.font {
            let mut font = self.settings.get().font.clone();
            font.size_px = self.settings.font_px();
            res.shared.set_font(&font, self.font_scale);
            self.cell_px = res.shared.cell_size();
            self.mirror.invalidate_layout();
        }
        if font_list {
            // The font database in memory: no file I/O.
            self.give_font_families(res.shared.font_families());
        }
    }
}
