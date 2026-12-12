//! What the renderer must pick up the next time it is locked
//! ([`RenderChanges`]): marked through the methods here, taken whole by the
//! paint step (`apply_render_changes` in `view`).

use super::ClientApp;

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
}
