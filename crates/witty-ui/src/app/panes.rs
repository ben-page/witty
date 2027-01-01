//! The panes, drawn: geometry, resizes, grid preparation, which pane the renderer dims, paint
//! callbacks and separators. Open activity panels are carved from their panes here and drawn by
//! `activity`. The scratch terminal is drawn over them (see `scratch`), then the search bar (see
//! `search`) or select mode's hint (see `select_mode`), and the Overview last: a sheet over the
//! whole window, chrome included, or all of the window but its menu bar when it has no workspace
//! (see `overview`). The glue of `crate::panes`.

use egui::{EventFilter, Frame, Id, Popup, Sense, Stroke, Ui, pos2, vec2};
use witty_core::grid_dims;
use witty_protocol::ClientMsg;
use witty_render::{PaneFocus, RenderResources, ViewKey};

use super::ClientApp;
use crate::chrome::EDGE_W;
use crate::command::Command;
use crate::menus::{pane_menu, scratch_menu, show_context_menu};
use crate::mirror::{LayoutInput, PaneRect};
use crate::overview::frame::OverlayRects;
use crate::panes::{GRAB, SCROLL_LANE};
use crate::scrollbar::THUMB_W;
use crate::term_view::{grid_fit_delta, sel_range};

/// Window resizes tried for `--grid` before giving up.
const MAX_FIT_ATTEMPTS: u8 = 5;

/// What the panes' input-and-layout step leaves for the steps after it: the
/// Overview's rects and its preview's grid rect (if it is open), and the
/// command a pane menu or panel picked.
#[derive(Clone, Copy)]
struct LaidOut {
    overview: Option<(OverlayRects, egui::Rect)>,
    picked: Option<Command>,
}

/// The terminal area's widget id: it holds widget focus (and the input
/// method) while no dialog is open.
pub(super) fn terminal_widget_id() -> Id {
    Id::unique("witty-terminal-focus")
}

/// Whether a widget drawn in this pass may find itself clicked: a pointer
/// button went down or up, or assistive technology asked for something.
fn clicking(ui: &Ui) -> bool {
    ui.input(|i| {
        i.pointer.any_pressed()
            || i.pointer.any_released()
            || i.events
                .iter()
                .any(|e| matches!(e, egui::Event::AccessKitActionRequest(_)))
    })
}

impl ClientApp {
    /// The panes area.
    pub(super) fn central(&mut self, ui: &mut Ui, rs: Option<&egui_wgpu::RenderState>) {
        self.draw_text_preview(ui);
        // Premultiplied, like the grid's clear: the default background only.
        let bg = crate::chrome::color32(self.settings.get().colors.background)
            .gamma_multiply(self.window_opacity());
        egui::CentralPanel::default()
            .frame(Frame::NONE.fill(bg))
            .show(ui, |ui| self.panes(ui, rs));
    }

    /// The panes, in four steps: the renderer's changes, input and layout,
    /// prepare and paint, the overlays. With no render state the two
    /// renderer steps are skipped (the tests' frames); a window always has
    /// one.
    fn panes(&mut self, ui: &mut Ui, rs: Option<&egui_wgpu::RenderState>) {
        let area = ui.max_rect();
        self.renderer_changes(rs);
        let laid = self.pane_input(ui, area);
        if let Some(rs) = rs {
            self.prepare_views(rs, laid.overview);
            self.paint_panes(ui);
        }
        self.pane_overlays(ui, laid);
    }

    /// The renderer's step before layout: a change of scale reaches the
    /// font (the layout reads the scale, so it is taken with or without a
    /// renderer), then the colour, font and look changes are applied.
    fn renderer_changes(&mut self, rs: Option<&egui_wgpu::RenderState>) {
        let ppp = self.ctx.pixels_per_point();
        // Both: the display's scale and the zoom can change together and leave their product as it was.
        let font_scale = self.ctx.native_pixels_per_point().unwrap_or(1.0);
        if (ppp - self.ppp).abs() > f32::EPSILON
            || (font_scale - self.font_scale).abs() > f32::EPSILON
        {
            self.ppp = ppp;
            self.font_scale = font_scale;
            self.mark_font_changed();
        }
        if let Some(rs) = rs {
            self.apply_render_changes(rs);
        }
    }

    /// Input and layout, which need no renderer: the widget focus hold,
    /// the geometry, the panels, the pane widgets, the
    /// pointer, the selection, the highlights, a waiting dialog and the
    /// input method, in that order. Returns what the later steps draw.
    fn pane_input(&mut self, ui: &mut Ui, area: egui::Rect) -> LaidOut {
        let layer = ui.layer_id();
        self.hold_widget_focus(ui, area);
        if self.mirror.needs_layout(area) {
            self.layout_geometry(area);
        }
        self.fit_grid();
        let overview = self.overview_layout(self.ctx.content_rect(), area);

        // Before the pane widgets, so the scratch terminal's (registered
        // last) takes the clicks where it covers a panel.
        self.git_pane(ui, area);
        let from_panel = self.draw_activity_panels(ui);
        self.aim_target_menu(layer);
        let picked = self.pane_widgets(ui).or(from_panel);
        self.pointer(layer);
        self.drop_files(layer);
        self.update_selection_ranges();
        self.mark_keyboard_pane();
        self.sync_link_view();
        self.update_search_highlights();
        self.update_select_cursor();
        // Before the input method's output, which a dialog changes. What the user picked or clicked this
        // frame may open its own dialog while it is drawn below, and goes first: a waiting one opens in
        // the next frame, which egui runs after any input.
        if picked.is_none() && !clicking(ui) {
            self.open_waiting_dialog();
        }
        // After the geometry, the pointer and the cursor: they are this frame's.
        self.ime_output(ui, area, overview.as_ref().map(|(_, grid)| *grid));
        // Ending a preedit above put the program's cursor back over select mode's.
        self.update_select_cursor();
        self.name_window(ui.ctx());
        self.accessible_terminal(ui);
        LaidOut { overview, picked }
    }

    /// Prepares every shown terminal's grid (and the Overview's preview) on
    /// the GPU, each for the rect it is drawn in ([`Self::drawn`]). Prepares
    /// again while an atlas eviction left a terminal prepared before it
    /// behind, then retires every view the frame did not prepare (#224).
    fn prepare_views(
        &mut self,
        rs: &egui_wgpu::RenderState,
        overview: Option<(OverlayRects, egui::Rect)>,
    ) {
        let ppp = self.ppp;
        let mut renderer = rs.renderer.write();
        let Some(res) = renderer.callback_resources.get_mut::<RenderResources>() else {
            return;
        };
        // A screen's scrollbar fade went with it from the mirror.
        for key in self.removed.drain(..) {
            res.remove(key);
        }
        let current = res.prepare_until_current(|res| {
            if let Some((rects, grid)) = overview
                && rects.shows_preview()
            {
                self.prepare_overview(res, rs, grid);
            }
            for i in 0..self.mirror.pane_count() {
                let Some(&pane) = self.mirror.nth_pane(i) else {
                    continue;
                };
                let drawn = self.drawn(&pane);
                if let Some(v) = self.mirror.term_mut(pane.term) {
                    let px = [drawn.width() * ppp, drawn.height() * ppp];
                    let key = ViewKey::Terminal(pane.term);
                    res.prepare(key, &rs.device, &rs.queue, &mut v.grid, px);
                }
            }
        });
        // The frame's views are prepared: those it did not draw (a
        // hidden tab's, a hidden scratch terminal's, a preview with
        // nothing to show) give their buffers back.
        res.retire_unprepared();
        if !current {
            self.ctx.request_repaint();
        }
    }

    /// Adds the tab's panes' paint callbacks: each terminal drawn where
    /// [`Self::drawn`] puts it, cut at its pane's grid (the scratch
    /// terminal's is added over them, in `draw_scratch`).
    fn paint_panes(&mut self, ui: &Ui) {
        for p in self.mirror.tab_panes() {
            if let Some(view) = self.mirror.term(p.term) {
                let grid = self.drawn(p);
                self.graphics.paint(
                    Some(crate::app::graphics::ImageView {
                        view,
                        scheme: &self.settings.get().colors,
                        chrome: &self.chrome,
                    }),
                    &ui.painter().with_clip_rect(p.grid),
                    ViewKey::Terminal(p.term),
                    grid,
                    grid.min,
                    self.cell_px,
                );
            }
        }
    }

    /// What draws over the panes: the failed commands' bars, the separators, the scrollbars, the
    /// scratch terminal, the search bar or select mode's hint, the notice,
    /// the link pill and the Overview; then the command a pane menu or panel
    /// picked is carried out.
    fn pane_overlays(&mut self, ui: &mut Ui, laid: LaidOut) {
        self.draw_failed_marks(ui, false);
        self.draw_lines(ui);
        self.draw_tab_scrollbars(ui);
        self.draw_layers(ui);
        // The scratch terminal covers the tab's bars under it; its own bar
        // comes after, over its fill.
        self.draw_scratch(ui);
        self.draw_failed_marks(ui, true);
        self.draw_scratch_scrollbars(ui);
        self.draw_search_bar(ui);
        self.draw_select_hint(ui);
        self.draw_quick_hints(ui);
        self.draw_notice(ui);
        self.draw_link_pill(ui);
        if let Some((rects, grid)) = laid.overview {
            self.draw_overview(&rects, grid);
        }
        if let Some(c) = laid.picked {
            self.run(c);
        }
    }

    /// Keeps widget focus on the terminal area so egui never moves it
    /// with Tab, arrows or Escape (those keys belong to the terminal).
    pub(super) fn hold_widget_focus(&self, ui: &mut Ui, area: egui::Rect) {
        if self.git.is_active() && !self.scratch_has_keyboard() && self.overview.is_none() {
            return;
        }
        let id = terminal_widget_id();
        let resp = ui.interact(area, id, Sense::focusable_noninteractive());
        if self.dialog.is_open() {
            return;
        }
        if !resp.has_focus() {
            resp.request_focus();
        }
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
    }

    /// For `--grid`: resizes the window until its single pane holds the
    /// requested grid, then stops (the user may resize freely afterwards).
    /// The chrome (menu bar, tab bar, padding) needs no arithmetic here: the
    /// pane's measured size tells how far off the window is.
    fn fit_grid(&mut self) {
        let [PaneRect { grid: inner, .. }] = self.mirror.tab_panes() else {
            return;
        };
        let Some(fit) = &mut self.grid_fit else {
            return;
        };
        let ppp = self.ppp;
        let window = self.ctx.viewport_rect().size();
        let grid_px = (inner.width() * ppp, inner.height() * ppp);
        match grid_fit_delta(fit.target, grid_px, self.cell_px) {
            None => {
                tracing::info!(
                    cols = fit.target.0,
                    rows = fit.target.1,
                    "window fits the grid"
                );
                self.grid_fit = None;
            }
            // The last resize has not been applied yet.
            Some(_) if fit.asked_at == Some(window) => {}
            Some(_) if fit.attempts >= MAX_FIT_ATTEMPTS => {
                tracing::warn!("the window manager did not allow the --grid size");
                self.grid_fit = None;
            }
            Some((dx, dy)) => {
                fit.attempts += 1;
                fit.asked_at = Some(window);
                let size = window + vec2(dx / ppp, dy / ppp);
                self.ctx
                    .send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            }
        }
    }

    /// Recomputes pane, separator and scratch terminal rectangles for `area`
    /// ([`crate::mirror::Mirror::lay_out`]).
    pub(super) fn layout_geometry(&mut self, area: egui::Rect) {
        let input = LayoutInput {
            panel: &self.settings.get().activity_panel,
            ppp: self.ppp,
            cell_px: self.cell_px,
            scratch_height: self.client_state.scratch_height(),
        };
        self.mirror.lay_out(area, &input);
    }

    /// Whether the window is in use now: focused, with its Overview closed
    /// (looking at an open Overview, or its preview with the keys, takes
    /// nothing back). When that starts, the panes may take their sizes back
    /// again ([`crate::mirror::Mirror::in_use_again`]). Called in every pass's
    /// `logic` too, since a hidden window has no pane pass to see its focus go.
    pub(super) fn note_in_use(&mut self) -> bool {
        let in_use = super::window_has_focus(&self.ctx) && self.overview.is_none();
        if in_use && !self.was_in_use {
            self.mirror.in_use_again();
        }
        self.was_in_use = in_use;
        in_use
    }

    /// Sends each pane's grid size when its terminal should take it
    /// ([`crate::term_view::ResizeTracker::to_send`]) and attaches the pane
    /// menus (the scratch terminal's last, so it is on top). Returns a
    /// command picked from a menu.
    ///
    /// A pane sends its size when it changes while its terminal is at the
    /// size it last sent. Once something else resized the terminal (typing
    /// into a preview), the pane takes the size back only while the window is
    /// in use: focused, with its Overview closed. Each time the window starts
    /// being in use, a terminal still sized elsewhere is taken back again.
    /// Every pane here is the active tab's or the shown scratch terminal's.
    pub(super) fn pane_widgets(&mut self, ui: &mut Ui) -> Option<Command> {
        let mut picked = None;
        let mut target_pick = None;
        let shift = ui.input(|i| i.modifiers.shift);
        let scratch = self.mirror.scratch_pane().map(|p| p.term);
        // Again after `logic`: a key in this pass can have closed the Overview.
        let in_use = self.note_in_use();
        for i in 0..self.mirror.pane_count() {
            let Some(&PaneRect {
                term,
                grid: inner,
                outer,
            }) = self.mirror.nth_pane(i)
            else {
                continue;
            };
            let (cols, rows) = self.cells_in(inner);
            // Under an upgrade's overlay the server takes no size: it is sent once the upgrade aborts.
            if !self.upgrade.holds_input()
                && let Some((cols, rows)) =
                    self.mirror
                        .size_to_send(term, (cols, rows), in_use, self.cell_pixels())
            {
                self.send(ClientMsg::Resize {
                    term,
                    cols,
                    rows,
                    cell_px: None,
                });
            }
            let resp = ui.interact(outer, Id::unique(("witty-pane", term.0)), Sense::CLICK);
            let reporting = self.reports_mouse(term);
            let menu_id = Popup::default_response_id(&resp);
            // A program that reads the mouse gets the click, unless Shift is held or it is on a
            // path or an image; its pane's menu stays once open.
            let offered = !reporting
                || shift
                || self.target_menu_in(term)
                || Popup::is_id_open(ui.ctx(), menu_id);
            if offered {
                show_context_menu(&resp, &self.chrome, |ui, styles| {
                    if let Some(pick) = self.target_rows(ui, term) {
                        target_pick = Some(pick);
                    }
                    let facts = self.window_facts_for_pane(term);
                    let c = if scratch == Some(term) {
                        scratch_menu(ui, &facts, styles)
                    } else {
                        pane_menu(ui, &facts, styles)
                    };
                    if c.is_some() {
                        picked = c;
                    }
                });
            }
        }
        if let Some(pick) = target_pick {
            self.run_target_pick(pick);
        }
        picked
    }

    /// The grid size `(cols, rows)` that fits the grid rect `grid`: what a
    /// pane of that rect asks its terminal for, and what the Overview's
    /// preview shows.
    pub(super) fn cells_in(&self, grid: egui::Rect) -> (u16, u16) {
        let px = witty_core::Rect {
            x: 0.0,
            y: 0.0,
            w: grid.width() * self.ppp,
            h: grid.height() * self.ppp,
        };
        let (cols, rows) = grid_dims(px, self.cell_px.0, self.cell_px.1);
        // The renderer draws no more rows than one buffer holds (#403); the floor of 1 is
        // `grid_dims`'s.
        (cols, self.grid_limit.rows(cols, rows).max(1))
    }

    /// Shows the selection in its terminal's grid; clears it elsewhere.
    fn update_selection_ranges(&mut self) {
        let selection = self.selection.current();
        for (t, v) in self.mirror.terms_mut() {
            v.grid.selection = selection
                .filter(|s| s.term == t)
                .and_then(|s| sel_range(s, &v.row_starts, v.grid.cols()));
        }
    }

    /// Marks which pane has the keyboard for the renderer: with more than
    /// one pane shown (the scratch terminal counts), every pane but the key
    /// target is unfocused, so it is dimmed and its cursor drawn hollow. A
    /// single pane is always focused.
    pub(super) fn mark_keyboard_pane(&mut self) {
        let keys = self.key_target();
        let several = self.mirror.pane_count() > 1;
        for i in 0..self.mirror.pane_count() {
            let Some(&PaneRect { term, .. }) = self.mirror.nth_pane(i) else {
                continue;
            };
            if let Some(v) = self.mirror.term_mut(term) {
                v.grid.focus = if several && keys != Some(term) {
                    PaneFocus::Unfocused
                } else {
                    PaneFocus::Focused
                };
            }
        }
    }

    /// The 1 px separators between split panes: the handles a resize drags.
    fn draw_lines(&self, ui: &Ui) {
        let painter = ui.painter();
        let line = Stroke::new(EDGE_W, self.chrome.divider);
        for s in self.mirror.separators() {
            let (a, b) = match s.dir {
                witty_core::SplitDir::Right => {
                    let x = s.grab.x + GRAB / 2.0;
                    (pos2(x, s.grab.y), pos2(x, s.grab.y + s.grab.h))
                }
                witty_core::SplitDir::Down => {
                    let y = s.grab.y + GRAB / 2.0;
                    (pos2(s.grab.x, y), pos2(s.grab.x + s.grab.w, y))
                }
            };
            painter.line_segment([a, b], line);
        }
    }
}

/// The scrollbar lane of a pane whose grid rect is `inner`: just right of the
/// grid, as tall as it.
pub(super) fn lane_rect(inner: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        pos2(inner.right(), inner.top()),
        pos2(inner.right() + SCROLL_LANE, inner.bottom()),
    )
}

/// The scrollbar lane of a pane, clipped to its whole rect `outer` (on a tiny
/// pane the grid collapses and [`lane_rect`] would overhang it); `None` when
/// what is left is narrower than the thumb. Hit-testing and drawing both use
/// this, so they never disagree.
pub(super) fn pane_lane(inner: egui::Rect, outer: egui::Rect) -> Option<egui::Rect> {
    let lane = lane_rect(inner).intersect(outer);
    (lane.width() >= THUMB_W && lane.height() > 0.0).then_some(lane)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panes::pane_grid_rect;

    #[test]
    fn a_splits_separator_is_the_divider() {
        use super::super::test_support::{FrameIn, shapes, split, term};
        use witty_protocol::SplitDir;
        for dir in [SplitDir::Right, SplitDir::Down] {
            let mut app = ClientApp::for_test();
            app.show(split(dir, term(1), term(2)));
            let out = app.frame(FrameIn::idle());
            let grab = app.mirror.separators()[0].grab;
            let mid = pos2(grab.x + grab.w / 2.0, grab.y + grab.h / 2.0);
            // The only line through the middle of the grab band.
            let through: Vec<Stroke> = shapes(&out)
                .into_iter()
                .filter_map(|s| match s {
                    egui::Shape::LineSegment { points, stroke }
                        if egui::Rect::from_two_pos(points[0], points[1])
                            .expand(0.5)
                            .contains(mid) =>
                    {
                        Some(*stroke)
                    }
                    _ => None,
                })
                .collect();
            let want = Stroke::new(1.0, app.chrome.divider);
            assert_eq!(through, [want], "{dir:?}");
        }
    }

    #[test]
    fn panes_without_the_keyboard_are_unfocused_only_when_several_show() {
        use super::super::test_support::{split, term, term_view, with_scratch};
        use witty_protocol::SplitDir;
        let mut app = ClientApp::for_test();
        app.show(split(SplitDir::Right, term(1), term(2)));
        app.add_term(term(1), term_view(80, 24, 0, 0));
        app.add_term(term(2), term_view(80, 24, 0, 0));
        app.add_term(term(9), term_view(80, 10, 0, 0));
        let focus = |app: &ClientApp, t| app.mirror.term(term(t)).expect("a screen").grid.focus;
        app.mirror.focus(term(1));
        app.mark_keyboard_pane();
        assert_eq!(app.key_target(), Some(term(1)));
        assert_eq!(
            (focus(&app, 1), focus(&app, 2)),
            (PaneFocus::Focused, PaneFocus::Unfocused)
        );
        // The keyboard moves right.
        app.mirror.focus(term(2));
        app.mark_keyboard_pane();
        assert_eq!(
            (focus(&app, 1), focus(&app, 2)),
            (PaneFocus::Unfocused, PaneFocus::Focused)
        );
        // One pane alone is drawn as is.
        let mut one = split(SplitDir::Right, term(1), term(2));
        one.tabs[0].layout_mut().expect("terminal tab").nodes =
            [witty_protocol::LayoutNode::Leaf(term(1))].into();
        app.show(one.clone());
        app.mirror.focus(term(1));
        app.mark_keyboard_pane();
        assert_eq!(focus(&app, 1), PaneFocus::Focused);
        // With the scratch terminal shown and holding the keyboard, the
        // tab's pane is unfocused.
        app.show(with_scratch(one, term(9)));
        // Its screen, kept once the scratch terminal is in the workspace.
        app.add_term(term(9), term_view(80, 10, 0, 0));
        app.scratch.has_keyboard = true;
        app.mark_keyboard_pane();
        assert_eq!(
            (focus(&app, 1), focus(&app, 9)),
            (PaneFocus::Unfocused, PaneFocus::Focused)
        );
    }

    #[test]
    fn pane_grid_rect_leaves_the_lane() {
        let outer = egui::Rect::from_min_size(pos2(10.0, 20.0), egui::vec2(400.0, 300.0));
        let g = pane_grid_rect(outer, 1.0);
        assert_eq!(
            g,
            egui::Rect::from_min_max(pos2(14.0, 24.0), pos2(398.0, 316.0))
        );
        let l = lane_rect(g);
        assert_eq!(l.min.x, 398.0);
        assert_eq!(l.max.x, 406.0);
        assert_eq!((l.min.y, l.max.y), (g.min.y, g.max.y));
        let g = pane_grid_rect(outer, 1.5);
        for v in [g.min.x, g.min.y, g.max.x, g.max.y] {
            let px = v * 1.5;
            assert!((px - px.round()).abs() < 1e-3, "{v} is not on a pixel");
        }
    }

    #[test]
    fn lane_is_clipped_to_the_pane() {
        let outer = egui::Rect::from_min_size(pos2(10.0, 20.0), egui::vec2(400.0, 300.0));
        let inner = pane_grid_rect(outer, 1.0);
        assert_eq!(pane_lane(inner, outer), Some(lane_rect(inner)));
        // 12 pt wide: the grid collapses at x = 14 and the lane still fits.
        let narrow = egui::Rect::from_min_size(pos2(10.0, 20.0), egui::vec2(12.0, 300.0));
        let lane = pane_lane(pane_grid_rect(narrow, 1.0), narrow).expect("a lane");
        assert_eq!((lane.min.x, lane.max.x), (14.0, 22.0));
        // 10 pt wide: the lane would overhang; clipped, the thumb still fits.
        let tiny = egui::Rect::from_min_size(pos2(10.0, 20.0), egui::vec2(10.0, 300.0));
        let lane = pane_lane(pane_grid_rect(tiny, 1.0), tiny).expect("a lane");
        assert_eq!((lane.min.x, lane.max.x), (14.0, 20.0));
        // 9 pt wide: 5 pt is left, narrower than the thumb.
        let tinier = egui::Rect::from_min_size(pos2(10.0, 20.0), egui::vec2(9.0, 300.0));
        assert_eq!(pane_lane(pane_grid_rect(tinier, 1.0), tinier), None);
    }
}
