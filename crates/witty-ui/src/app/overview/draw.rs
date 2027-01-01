//! The Overview overlay drawn: its layout and the preview's grid rect, what the preview
//! shows, and the frame's draw with what the pointer did.

use egui::Rect;
use witty_render::{GridView, RenderResources};

use super::super::ClientApp;
use super::super::panes::terminal_widget_id;
use crate::chrome::color32;
use crate::ime::ImeTarget;
use crate::overview::frame::{self, Look, OverlayRects};
use crate::overview::preview::{PREVIEW_PAD, preview_key};
use crate::panes::grid_rect;

impl ClientApp {
    /// The overlay's layout and the preview's grid rect (snapped like a
    /// pane's), for the whole window `window` and the pane area `area`.
    pub(in crate::app) fn overview_layout(
        &self,
        window: Rect,
        area: Rect,
    ) -> Option<(OverlayRects, Rect)> {
        self.overview.as_ref()?;
        // Manage and Messages use the whole sheet and suspend the terminal preview.
        if matches!(
            self.dialog.as_ref(),
            Some(super::super::Dialog::WorkspaceManager(_) | super::super::Dialog::Messages(_))
        ) {
            return None;
        }
        let rects = frame::layout(window, area, self.has_workspace());
        let inset = PREVIEW_PAD - crate::panes::PANE_PAD;
        Some((rects, grid_rect(rects.preview.shrink(inset), self.ppp)))
    }

    /// The grid size `(cols, rows)` that fits the preview's grid rect
    /// `grid`: the most of the terminal the preview shows.
    pub(in crate::app) fn preview_fit(&self, grid: Rect) -> (u16, u16) {
        self.cells_in(grid)
    }

    /// Copies the part of the previewed grid that fits `grid` and prepares
    /// it for drawing (under its own renderer key).
    pub(in crate::app) fn prepare_overview(
        &mut self,
        res: &mut RenderResources,
        rs: &egui_wgpu::RenderState,
        grid: Rect,
    ) {
        let px = [grid.width() * self.ppp, grid.height() * self.ppp];
        let Some(shown) = self.preview_grid(grid) else {
            return;
        };
        res.prepare(preview_key(), &rs.device, &rs.queue, shown, px);
    }

    /// The GPU-free half of [`Self::prepare_overview`]: the previewed
    /// terminal's grid, copied to fit `grid` from the screen the overlay
    /// paints (see
    /// [`OverviewState::screen`](crate::overview::overlay::OverviewState::screen)); `None` with
    /// nothing to show.
    pub(in crate::app) fn preview_grid(&mut self, grid: Rect) -> Option<&mut GridView> {
        let term = self.previewed()?;
        let fit = self.preview_fit(grid);
        let own = Self::own_screen(&self.mirror, term);
        self.overview.as_mut()?.sync_shown(own, fit)
    }

    /// Draws the overlay, then applies what the pointer did, repainting so
    /// a change shows without further input, and carries out its effects.
    pub(in crate::app) fn draw_overview(&mut self, rects: &OverlayRects, grid: Rect) {
        let facts = self.overview_facts();
        let bg =
            color32(self.settings.get().colors.background).gamma_multiply(self.window_opacity());
        let term = self.previewed();
        let own = term.and_then(|t| Self::own_screen(&self.mirror, t));
        let has_screen = term.is_some()
            && self
                .overview
                .as_ref()
                .is_some_and(|ov| ov.screen(own).is_some());
        let look = Look {
            chrome: self.chrome,
            bg,
        };
        let rows = self.settings.get().overview.rows;
        let preedit = self.ime.preedit_in(ImeTarget::OverviewSearch);
        let fit = self.preview_fit(grid);
        let Some(ov) = &mut self.overview else { return };
        ov.set_lines(rows, rects.list.width());
        // During upgrade, paint the Overview under the veil without changing
        // the preview the server knows or acting on clicks through the veil.
        let held = self.upgrade.holds_input();
        if !held {
            ov.set_preview_drawn(rects.shows_preview());
        }
        if rects.shows_preview() && ov.screen(own).is_some_and(|v| v.images.is_some()) {
            ov.sync_shown(own, fit);
        }
        let f = frame::draw(
            &self.ctx,
            ov,
            rects,
            has_screen.then_some(grid),
            &look,
            preedit,
            |painter| {
                let (col, row) = ov.preview().origin();
                let offset = egui::vec2(
                    f32::from(col) * self.cell_px.0,
                    f32::from(row) * self.cell_px.1,
                ) / self.ppp;
                self.graphics.paint(
                    ov.screen(own).map(|view| crate::app::graphics::ImageView {
                        view,
                        scheme: &self.settings.get().colors,
                        chrome: &self.chrome,
                    }),
                    painter,
                    preview_key(),
                    grid,
                    grid.min - offset,
                    self.cell_px,
                );
            },
        );
        // egui's focus stays on the pane area, which takes the Overview's keys.
        if let Some(row) = f.focused_row() {
            self.ctx
                .accesskit_node_builder(terminal_widget_id(), |node| {
                    node.set_active_descendant(row.accesskit_id());
                });
        }
        if held {
            return;
        }
        if let Some((rect, caret)) = f.search_caret() {
            self.ime_field_drawn(&self.ctx, ImeTarget::OverviewSearch, rect, caret);
        }
        let Some(ov) = &mut self.overview else { return };
        if ov.apply(f, facts) {
            self.ctx.request_repaint();
        }
        self.overview_effects();
        // Rebuild now what a click changed, repainting so it shows.
        self.refresh_overview();
    }
}
