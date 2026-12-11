//! Drawing: the menu bar, the "server stopped" banner, the tab bar, notices,
//! and the panes (geometry, resizes, grid preparation, which pane the
//! renderer dims, paint callbacks and separators). Open activity panels are carved from
//! their panes here and drawn by `activity_view`. The scratch terminal is
//! drawn over them (see `scratch`), then the search bar (see `search`) or
//! select mode's hint (see `select_mode`), and the Overview last: a panel
//! over the whole window, chrome included, or all of the window under the
//! menu bar when it has no workspace (see `overview`).

use egui::{
    Align, Color32, EventFilter, Frame, Id, Layout, Margin, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use jetty_config::TabPosition;
use jetty_core::grid_dims;
use jetty_protocol::{ClientMsg, MouseMode};
use jetty_render::{PaneFocus, RenderResources, TermCallback, ViewKey};

use super::banner::BannerAction;
use super::{ClientApp, Confirmed, Dialog};
use crate::command::Command;
use crate::menus::mode::MenuBarMode;
use crate::menus::{MenuPick, OverviewButton, menu_bar, pane_menu, scratch_menu};
use crate::mirror::{LayoutInput, PaneRect};
use crate::overview::frame::OverlayRects;
use crate::panes::{GRAB, SCROLL_LANE};
use crate::scrollbar::THUMB_W;
use crate::tabs::{TabBarModel, tab_bar};
use crate::term_view::{grid_fit_delta, sel_range};
use crate::workspaces::workspace_switcher;

/// Window resizes tried for `--grid` before giving up.
const MAX_FIT_ATTEMPTS: u8 = 5;

/// What the menu bar draws of menu mode while it is off.
static MENU_OFF: MenuBarMode = MenuBarMode::Off;

/// The confirmation "Restart server" shows.
pub(super) fn restart_server_dialog() -> Dialog {
    Dialog::Confirm {
        text: "Restarting the Jetty server ends every terminal in every workspace, including \
               detached ones."
            .to_owned(),
        ok: "Restart server",
        then: Confirmed::RestartServer,
    }
}

/// The banner's fill: a dark red, whatever the scheme.
const BANNER_FILL: Color32 = Color32::from_rgb(0x6b, 0x24, 0x24);

/// The "server stopped" banner's panel: its own fill, no separator line.
fn banner_panel() -> egui::Panel {
    egui::Panel::top("jetty-banner")
        .frame(
            Frame::new()
                .fill(BANNER_FILL)
                .inner_margin(Margin::symmetric(8, 4)),
        )
        .show_separator_line(false)
}

/// The banner button's look: white text on reds a step lighter than the
/// banner, whatever the scheme (the chrome's text and fills are made for
/// the chrome background, not for the banner's red).
fn banner_button_style(style: &mut egui::Style) {
    let w = &mut style.visuals.widgets;
    for (v, fill) in [
        (&mut w.inactive, Color32::from_rgb(0x8a, 0x34, 0x34)),
        (&mut w.hovered, Color32::from_rgb(0x9e, 0x3d, 0x3d)),
        (&mut w.active, Color32::from_rgb(0x7a, 0x2c, 0x2c)),
    ] {
        v.weak_bg_fill = fill;
        v.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    }
}

/// What the panes' input-and-layout step leaves for the steps after it: the
/// Overview's rects and its preview's grid rect (if it is open), and the
/// command a pane menu, panel or pill picked.
#[derive(Clone, Copy)]
struct LaidOut {
    overview: Option<(OverlayRects, egui::Rect)>,
    picked: Option<Command>,
}

/// The terminal area's focus widget: it holds keyboard focus (and the input
/// method) while no dialog is open.
pub(super) fn terminal_focus_id() -> Id {
    Id::unique("jetty-terminal-focus")
}

impl ClientApp {
    /// The menu bar, the banner and the tab bar.
    pub(super) fn chrome(&mut self, ui: &mut Ui) {
        let mut picked: Option<Command> = None;
        let mut bar = None;
        let menu_frame = crate::chrome::menu_frame(&self.chrome);
        egui::Panel::top("jetty-menu")
            .frame(menu_frame)
            .show_separator_line(false)
            .show(ui, |ui| {
                let cx = self.window_facts();
                let (mode, highlight) = self
                    .mode
                    .menu()
                    .map_or((&MENU_OFF, None), |on| (&on.mode, on.highlight));
                let overview = OverviewButton {
                    count: self.mirror.needs_you(),
                    open: self.overview.is_some(),
                    shown: cx.has_workspace,
                };
                bar = menu_bar(ui, &cx, mode, highlight, &self.chrome, overview);
            });
        match bar {
            None => {}
            Some(MenuPick::Run(c)) => {
                // Picked with the mouse, from menu mode's drop-down too.
                if self.mode.menu().is_some() {
                    self.end_mode();
                }
                picked = Some(c);
            }
            Some(MenuPick::OpenSubmenu { depth, index }) => {
                if let Some(on) = self.mode.menu_mut() {
                    on.open_child(depth, index);
                }
            }
        }

        if let Some((text, action)) = self.current_banner() {
            let mut clicked = false;
            let mut later = false;
            // The buttons are laid out first, from the right edge, so they
            // stay in the window; the text wraps in the width they leave.
            banner_panel().show(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.scope(|ui| {
                        banner_button_style(ui.style_mut());
                        match action {
                            BannerAction::None => {}
                            BannerAction::Reconnect => clicked = ui.button("Restart").clicked(),
                            BannerAction::RestartNowOrLater { .. } => {
                                later = ui.button("Later").clicked();
                                clicked = ui.button("Restart Now…").clicked();
                            }
                        }
                    });
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(text).color(Color32::WHITE)).wrap());
                    });
                });
            });
            match action {
                BannerAction::Reconnect if clicked => self.restart(),
                BannerAction::RestartNowOrLater { closes_window } => {
                    if clicked {
                        self.ask_restart_server();
                    } else if later {
                        self.later(closes_window);
                    }
                }
                _ => {}
            }
        }

        if let Some(c) = self.tab_panel(ui) {
            picked = Some(c);
        }

        if let Some(c) = picked {
            self.run(c);
        }
    }

    /// Titles the window after the shown workspace (`"<name> | Jetty"`),
    /// sending the title only when the name changes.
    pub(super) fn sync_title(&mut self) {
        if let Some(title) = self
            .title
            .update(self.mirror.workspace().map(|w| w.name.as_str()))
        {
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }

    /// The opacity actually drawn: a window opened opaque cannot show the desktop, so it stays
    /// at 1.0 whatever the setting says.
    pub(super) fn window_opacity(&self) -> f32 {
        if self.transparent {
            self.settings.get().window.opacity
        } else {
            1.0
        }
    }

    /// The tab bar, at the top or bottom as set, with the workspace switcher
    /// left of it in switcher and single window mode (wrapped rows stay to
    /// its right). Returns the command picked, if any.
    fn tab_panel(&mut self, ui: &mut Ui) -> Option<Command> {
        // Taken out while the bar draws, so the facts can borrow the whole
        // window (moving the buffers allocates nothing).
        let mut tab_rects = std::mem::take(&mut self.windows.tab_rects);
        let mut cache = std::mem::take(&mut self.windows.tab_bar_cache);
        let picked = self.draw_tab_panel(ui, &mut cache, &mut tab_rects);
        self.windows.tab_rects = tab_rects;
        self.windows.tab_bar_cache = cache;
        picked
    }

    /// [`Self::tab_panel`]'s drawing, with the bar's buffers.
    fn draw_tab_panel(
        &self,
        ui: &mut Ui,
        cache: &mut crate::tabs::TabBarCache,
        tab_rects: &mut Vec<egui::Rect>,
    ) -> Option<Command> {
        let ws = self.mirror.workspace()?;
        let entries = self.workspaces.switcher.as_slice();
        let switcher = self.settings.get().workspaces.window_mode.switches();
        let tab_facts = |tab| self.window_facts_for_tab(tab);
        let frame = crate::chrome::bar_frame(&self.chrome);
        // The whole bar, its frame included, takes at most a third of the
        // window's height: the panes always keep some.
        let max_height = ui.ctx().content_rect().height() / 3.0 - frame.total_margin().sum().y;
        let model = TabBarModel {
            tabs: &ws.tabs,
            decos: self.mirror.tab_decos(),
            active: usize::try_from(ws.active_tab).unwrap_or(usize::MAX),
            style: self.settings.tab_style(),
            max_height,
            profiles: &self.profiles.labels,
            shortcuts: &self.new_shortcuts,
            facts: self.window_facts(),
            tab_facts: &tab_facts,
            terminals: self.mirror.statuses(),
            colors: &self.chrome,
        };
        let panel = match self.settings.tab_position() {
            TabPosition::Bottom => egui::Panel::bottom("jetty-tabs"),
            // Top, and any position added later until it is drawn.
            _ => egui::Panel::top("jetty-tabs"),
        };
        let bar = panel
            .frame(frame)
            .show_separator_line(false)
            .show(ui, |ui| {
                let mut tabs = |ui: &mut Ui| tab_bar(ui, &model, cache, tab_rects).picked;
                if switcher {
                    ui.horizontal_top(|ui| {
                        let chosen = workspace_switcher(ui, entries, &ws.name, &self.chrome);
                        let from_tabs = ui.vertical(|ui| tabs(ui)).inner;
                        chosen.or(from_tabs)
                    })
                    .inner
                } else {
                    tabs(ui)
                }
            });
        self.tab_bar_drawn(bar.response.rect);
        bar.inner
    }

    /// The panes area.
    pub(super) fn central(&mut self, ui: &mut Ui, rs: Option<&egui_wgpu::RenderState>) {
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
            self.prepare_and_paint(ui, rs, laid.overview);
        }
        self.pane_overlays(ui, laid);
    }

    /// The renderer's step before layout: a change of scale reaches the
    /// font (the layout reads the scale, so it is taken with or without a
    /// renderer), then the colour, font and look changes are applied.
    fn renderer_changes(&mut self, rs: Option<&egui_wgpu::RenderState>) {
        let ppp = self.ctx.pixels_per_point();
        if (ppp - self.ppp).abs() > f32::EPSILON {
            self.ppp = ppp;
            self.render_changes.font = true;
        }
        if let Some(rs) = rs {
            self.apply_render_changes(rs);
        }
    }

    /// Input and layout, which need no renderer: the keyboard focus hold,
    /// the geometry, the preview's hold, the panels, the pane widgets, the
    /// pointer, the selection, the highlights and the input method, in that
    /// order. Returns what the later steps draw.
    fn pane_input(&mut self, ui: &mut Ui, area: egui::Rect) -> LaidOut {
        let layer = ui.layer_id();
        self.hold_keyboard_focus(ui, area);
        if self.mirror.needs_layout(area) {
            self.layout_geometry(area);
        }
        self.fit_grid();
        let overview = self.overview_layout(self.ctx.content_rect(), area);
        // Before the pane widgets, which leave a held terminal alone and
        // send the pane's size for one just let go.
        self.sync_preview_hold(overview.map(|(_, grid)| grid));

        // Before the pane widgets, so the scratch terminal's (registered
        // last) takes the clicks where it covers a panel.
        let from_panel = self.draw_activity_panels(ui);
        let from_pill = self.draw_activity_pills(ui);
        let picked = self.pane_widgets(ui).or(from_panel).or(from_pill);
        self.pointer(layer);
        self.update_selection_ranges();
        self.update_pane_focus();
        self.sync_link_view();
        self.update_search_highlights();
        self.update_select_cursor();
        // After the geometry, the pointer and the cursor: they are this frame's.
        self.ime_output(ui, area);
        // Ending a preedit above put the program's cursor back over select mode's.
        self.update_select_cursor();
        LaidOut { overview, picked }
    }

    /// Prepares every shown terminal's grid (and the Overview's preview) on
    /// the GPU and adds the panes' paint callbacks. Prepares again while an
    /// atlas eviction left a terminal prepared before it behind.
    fn prepare_and_paint(
        &mut self,
        ui: &Ui,
        rs: &egui_wgpu::RenderState,
        overview: Option<(OverlayRects, egui::Rect)>,
    ) {
        let ppp = self.ppp;
        {
            let mut renderer = rs.renderer.write();
            let Some(res) = renderer.callback_resources.get_mut::<RenderResources>() else {
                return;
            };
            // A screen's scrollbar fade went with it from the mirror.
            for key in self.removed.drain(..) {
                res.remove(key);
            }
            let current = res.prepare_until_current(|res| {
                if let Some((_, grid)) = overview {
                    self.prepare_overview(res, rs, grid);
                }
                for i in 0..self.mirror.pane_count() {
                    let Some(&PaneRect { term, grid, .. }) = self.mirror.nth_pane(i) else {
                        continue;
                    };
                    if let Some(v) = self.mirror.term_mut(term) {
                        let px = [grid.width() * ppp, grid.height() * ppp];
                        let key = ViewKey::Terminal(term);
                        res.prepare(key, &rs.device, &rs.queue, &mut v.grid, px);
                    }
                }
            });
            if !current {
                self.ctx.request_repaint();
            }
        }
        for p in self.mirror.tab_panes() {
            if self.mirror.term(p.term).is_some() {
                ui.painter().add(egui_wgpu::Callback::new_paint_callback(
                    p.grid,
                    TermCallback {
                        key: ViewKey::Terminal(p.term),
                    },
                ));
            }
        }
    }

    /// What draws over the panes: the separators, the scrollbars, the
    /// scratch terminal, the search bar or select mode's hint, the notice,
    /// the link pill and the Overview; then the command a pane menu or panel
    /// picked is carried out.
    fn pane_overlays(&mut self, ui: &mut Ui, laid: LaidOut) {
        self.draw_lines(ui);
        self.draw_tab_scrollbars(ui);
        // The scratch terminal covers the tab's bars under it; its own bar
        // comes after, over its fill.
        self.draw_scratch(ui);
        self.draw_scratch_scrollbars(ui);
        self.draw_search_bar(ui);
        self.draw_select_hint(ui);
        self.draw_notice(ui);
        self.draw_link_pill(ui);
        if let Some((rects, grid)) = laid.overview {
            self.draw_overview(&rects, grid);
        }
        if let Some(c) = laid.picked {
            self.run(c);
        }
    }

    /// The banner's Restart Now…: asks before stopping the older server.
    pub(super) fn ask_restart_server(&mut self) {
        self.open_dialog(restart_server_dialog());
    }

    /// Keeps keyboard focus on the terminal area so egui never moves focus
    /// with Tab, arrows or Escape (those keys belong to the terminal).
    pub(super) fn hold_keyboard_focus(&self, ui: &mut Ui, area: egui::Rect) {
        let id = terminal_focus_id();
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

    /// Applies color, font, emoji font, cursor style, opacity, unfocused dim, ligature and scale changes to the
    /// renderer, and gives a newly opened settings dialog the installed font families.
    fn apply_render_changes(&mut self, rs: &egui_wgpu::RenderState) {
        let changes = std::mem::take(&mut self.render_changes);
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
            res.shared.set_colors(&self.settings.get().colors);
            let (hover, armed) = crate::chrome::link_colors(&self.chrome);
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
            res.shared.set_font(&font, self.ppp);
            self.cell_px = res.shared.cell_size();
            self.mirror.invalidate_layout();
        }
        if font_list && let Some(Dialog::Settings(d)) = self.dialog.as_mut() {
            // The font database in memory: no file I/O.
            d.fonts = res.shared.font_families();
        }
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
            scratch_height: self.client_state.scratch_height,
        };
        self.mirror.lay_out(area, &input);
    }

    /// Sends resizes for panes whose grid size changed (not for one the
    /// Overview's preview holds, see `preview_hold`) and attaches the pane
    /// menus (the scratch terminal's last, so it is on top). Returns a
    /// command picked from a menu.
    pub(super) fn pane_widgets(&mut self, ui: &mut Ui) -> Option<Command> {
        let mut picked = None;
        let shift = ui.input(|i| i.modifiers.shift);
        let scratch = self.mirror.scratch_pane().map(|p| p.term);
        for i in 0..self.mirror.pane_count() {
            let Some(&PaneRect {
                term,
                grid: inner,
                outer,
            }) = self.mirror.nth_pane(i)
            else {
                continue;
            };
            let px = jetty_core::Rect {
                x: 0.0,
                y: 0.0,
                w: inner.width() * self.ppp,
                h: inner.height() * self.ppp,
            };
            let (cols, rows) = grid_dims(px, self.cell_px.0, self.cell_px.1);
            // The preview holds its terminal at the preview's size.
            if !self.holds_size(term) && self.mirror.resize_changed(term, (cols, rows)) {
                self.send(ClientMsg::Resize { term, cols, rows });
            }
            let resp = ui.interact(outer, Id::unique(("jetty-pane", term.0)), Sense::CLICK);
            let reporting = self
                .mirror
                .term(term)
                .is_some_and(|v| v.modes.mouse != MouseMode::Off);
            if !reporting || shift || resp.context_menu_opened() {
                let styles = crate::chrome::menu_styles(ui.ctx(), &self.chrome);
                let menu = egui::Popup::context_menu(&resp).style(styles.popup.clone());
                menu.show(|ui| {
                    let facts = self.window_facts_for_pane(term);
                    let c = if scratch == Some(term) {
                        scratch_menu(ui, &facts, &styles)
                    } else {
                        pane_menu(ui, &facts, &styles)
                    };
                    if c.is_some() {
                        picked = c;
                    }
                });
            }
        }
        picked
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
    pub(super) fn update_pane_focus(&mut self) {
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
        let line = Stroke::new(1.0, ui.visuals().widgets.noninteractive.bg_stroke.color);
        for s in self.mirror.separators() {
            let (a, b) = match s.dir {
                jetty_core::SplitDir::Right => {
                    let x = s.grab.x + GRAB / 2.0;
                    (pos2(x, s.grab.y), pos2(x, s.grab.y + s.grab.h))
                }
                jetty_core::SplitDir::Down => {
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
    use super::super::test_support::FrameIn;
    use super::*;
    use crate::panes::pane_grid_rect;

    #[test]
    fn panes_without_the_keyboard_are_unfocused_only_when_several_show() {
        use super::super::test_support::{split, term, term_view, with_scratch};
        use jetty_protocol::SplitDir;
        let mut app = ClientApp::for_test();
        app.show(split(SplitDir::Right, term(1), term(2)));
        app.add_term(term(1), term_view(80, 24, 0, 0));
        app.add_term(term(2), term_view(80, 24, 0, 0));
        app.add_term(term(9), term_view(80, 10, 0, 0));
        let focus = |app: &ClientApp, t| app.mirror.term(term(t)).expect("a screen").grid.focus;
        app.mirror.focus(term(1));
        app.update_pane_focus();
        assert_eq!(app.key_target(), Some(term(1)));
        assert_eq!(
            (focus(&app, 1), focus(&app, 2)),
            (PaneFocus::Focused, PaneFocus::Unfocused)
        );
        // The keyboard moves right.
        app.mirror.focus(term(2));
        app.update_pane_focus();
        assert_eq!(
            (focus(&app, 1), focus(&app, 2)),
            (PaneFocus::Unfocused, PaneFocus::Focused)
        );
        // One pane alone is drawn as is.
        let mut one = split(SplitDir::Right, term(1), term(2));
        one.tabs[0].layout.nodes = [jetty_protocol::LayoutNode::Leaf(term(1))].into();
        app.show(one.clone());
        app.mirror.focus(term(1));
        app.update_pane_focus();
        assert_eq!(focus(&app, 1), PaneFocus::Focused);
        // With the scratch terminal shown and holding the keyboard, the
        // tab's pane is unfocused.
        app.show(with_scratch(one, term(9)));
        // Its screen, kept once the scratch terminal is in the workspace.
        app.add_term(term(9), term_view(80, 10, 0, 0));
        app.scratch.focus = true;
        app.update_pane_focus();
        assert_eq!(
            (focus(&app, 1), focus(&app, 9)),
            (PaneFocus::Unfocused, PaneFocus::Focused)
        );
    }

    #[test]
    fn the_window_is_titled_after_its_workspace_once_per_change() {
        let title_commands = |out: &egui::FullOutput| -> Vec<String> {
            out.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .filter_map(|c| match c {
                    egui::ViewportCommand::Title(t) => Some(t.clone()),
                    _ => None,
                })
                .collect()
        };
        let mut app = ClientApp::for_test();
        let mut ws = jetty_protocol::WorkspaceView::default();
        ws.name = jetty_protocol::WireName::cut("api");
        app.show(ws);
        let area = super::super::test_support::AREA;
        let out = app.pass_in(area, 1.0, Vec::new(), |app, _| app.sync_title());
        assert_eq!(title_commands(&out), ["api | Jetty"]);
        let out = app.pass_in(area, 2.0, Vec::new(), |app, _| app.sync_title());
        assert_eq!(title_commands(&out), Vec::<String>::new());
        let mut renamed = app.mirror.workspace().cloned().expect("a workspace");
        renamed.name = jetty_protocol::WireName::cut("web");
        app.show(renamed);
        let out = app.pass_in(area, 3.0, Vec::new(), |app, _| app.sync_title());
        assert_eq!(title_commands(&out), ["web | Jetty"]);
    }

    /// The titles one frame of `sync_title` sends to the window.
    fn titles_sent(app: &mut ClientApp, t: f64) -> Vec<String> {
        let out = app.pass_in(super::super::test_support::AREA, t, Vec::new(), |app, _| {
            app.sync_title();
        });
        out.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .filter_map(|c| match c {
                egui::ViewportCommand::Title(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    }

    fn named(id: u64, name: &str) -> jetty_protocol::WorkspaceView {
        let mut ws = jetty_protocol::WorkspaceView::default();
        ws.id = jetty_protocol::WorkspaceId::from(id);
        ws.name = jetty_protocol::WireName::cut(name);
        ws
    }

    #[test]
    fn title_follows_a_rename() {
        let mut app = ClientApp::for_test();
        app.show(named(1, "api"));
        assert_eq!(titles_sent(&mut app, 1.0), ["api | Jetty"]);
        app.show(named(1, "web"));
        assert_eq!(titles_sent(&mut app, 2.0), ["web | Jetty"]);
    }

    #[test]
    fn title_follows_a_switch() {
        let mut app = ClientApp::for_test();
        app.show(named(1, "api"));
        assert_eq!(titles_sent(&mut app, 1.0), ["api | Jetty"]);
        app.show(named(2, "docs"));
        assert_eq!(titles_sent(&mut app, 2.0), ["docs | Jetty"]);
    }

    #[test]
    fn title_returns_to_jetty_without_a_workspace() {
        let mut app = ClientApp::for_test();
        app.show(named(1, "api"));
        assert_eq!(titles_sent(&mut app, 1.0), ["api | Jetty"]);
        let _ = app.mirror.reset();
        assert_eq!(titles_sent(&mut app, 2.0), ["Jetty"]);
    }

    #[test]
    fn the_banner_button_reads_on_every_scheme() {
        use crate::chrome::{apply_style_to, chrome_colors, contrast32};
        for name in jetty_config::SCHEME_NAMES {
            let mut st = egui::Style::default();
            apply_style_to(
                &mut st,
                &chrome_colors(&jetty_config::scheme(name).unwrap()),
            );
            banner_button_style(&mut st);
            let w = &st.visuals.widgets;
            for (state, v) in [
                ("rest", w.inactive),
                ("hover", w.hovered),
                ("pressed", w.active),
            ] {
                // A transparent fill shows the banner's own.
                let fill = if v.weak_bg_fill.a() == 0 {
                    BANNER_FILL
                } else {
                    v.weak_bg_fill
                };
                let r = contrast32(v.fg_stroke.color, fill);
                assert!(r >= 4.5, "{name}: banner button text at {state} is {r:.2}");
            }
        }
    }

    /// The line segments a panel drew in one headless frame.
    fn panel_lines(panel: impl FnOnce() -> egui::Panel) -> usize {
        let ctx = egui::Context::default();
        let mut panel = Some(panel);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            if let Some(p) = panel.take() {
                p().show(ui, |ui| ui.label("notice"));
            }
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter(|cs| matches!(cs.shape, egui::Shape::LineSegment { .. }))
            .count()
    }

    #[test]
    fn the_banner_draws_no_separator_line() {
        assert_eq!(panel_lines(banner_panel), 0, "banner");
    }

    #[test]
    fn a_long_banner_wraps_inside_a_narrow_window() {
        use super::super::test_support::window;
        let screen = window(600.0, 400.0);
        let mut app = ClientApp::for_test();
        crate::chrome::install_fonts(&app.ctx);
        app.link = super::super::Link::Failed("The Jetty server could not start. ".repeat(6));
        let mut out = None;
        for t in 1..=3 {
            out = Some(app.pass_in(screen, f64::from(t), Vec::new(), |app, ui| {
                app.chrome(ui);
            }));
        }
        let texts: Vec<(String, egui::Rect)> = out
            .expect("a frame")
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Text(t) => {
                    Some((t.galley.text().to_owned(), t.visual_bounding_rect()))
                }
                _ => None,
            })
            .collect();
        assert!(
            texts.iter().any(|(t, _)| t == "Restart"),
            "no Restart button: {texts:?}"
        );
        let (_, body) = texts
            .iter()
            .find(|(t, _)| t.starts_with("The Jetty server could not start."))
            .expect("the banner's text");
        assert!(body.left() < 20.0, "the text starts at {}", body.left());
        assert!(body.height() > 30.0, "one line, {} high", body.height());
        for (text, rect) in &texts {
            assert!(
                rect.right() <= screen.right(),
                "{text:?} ends at {} in a window {} wide",
                rect.right(),
                screen.width()
            );
        }
    }

    /// A workspace of `n` tabs (ids 1 to `n`, each terminals 1 and 2 side by
    /// side), the last one active.
    fn many_tabs(n: u64) -> jetty_protocol::WorkspaceView {
        use super::super::test_support::{split, term};
        let mut ws = split(jetty_protocol::SplitDir::Right, term(1), term(2));
        let first = ws.tabs.remove(0);
        ws.tabs = jetty_protocol::WireVec::cut(
            (1..=n)
                .map(|i| {
                    let mut tab = first.clone();
                    tab.id = jetty_protocol::TabId::from(i);
                    tab.title = jetty_protocol::WireChars::cut(format!("tab {i}"));
                    tab
                })
                .collect(),
        );
        ws.active_tab = u32::try_from(n - 1).unwrap();
        ws
    }

    /// One window frame in a window of `screen` at `time`. Returns the
    /// space the chrome (the menu bar, the banner and the tab bar) left the
    /// panes: the area the frame laid them out in.
    fn chrome_frame(app: &mut ClientApp, screen: egui::Rect, time: f64) -> egui::Rect {
        app.frame(FrameIn::idle().at(time).screen(screen));
        app.mirror.area()
    }

    #[test]
    fn wrap_style_leaves_the_panes_their_height() {
        use super::super::test_support::{term, window};
        // A tall window with rows enough to fill it, and a short one.
        for (screen, n) in [(window(1200.0, 800.0), 400), (window(1200.0, 150.0), 60)] {
            let h = screen.height();
            // Where the panes start with no tab bar: below the menu bar and
            // the banner (the test app has no connection).
            let mut bare = ClientApp::for_test();
            crate::chrome::install_fonts(&bare.ctx);
            let above = (1..=3)
                .map(|t| chrome_frame(&mut bare, screen, f64::from(t)))
                .last()
                .unwrap()
                .top();

            let mut app = ClientApp::for_test();
            crate::chrome::install_fonts(&app.ctx);
            app.settings.choose_tab_style(jetty_config::TabStyle::Wrap);
            app.show(many_tabs(n));
            let mut left = egui::Rect::NOTHING;
            // Half a second of egui's clock: any scroll's animation ends.
            for i in 0..30 {
                left = chrome_frame(&mut app, screen, 1.0 + f64::from(i) / 60.0);
            }
            let bar = left.top() - above;
            assert!(bar <= h / 3.0 + 0.5, "{h}: the bar takes {bar} of {h}");
            let (_, pane) = app.pane_rects(term(1));
            assert!(
                pane.height() > 0.0 && pane.height() >= h - above - h / 3.0 - 1.0,
                "{h}: the panes keep their height: {pane:?}"
            );
            // The active tab, on the last row, past the cap, is scrolled into view.
            let active = app.windows.tab_rects[usize::try_from(n - 1).unwrap()];
            assert!(
                active.height() >= crate::tabs::TAB_H - 0.5
                    && active.top() >= above
                    && active.bottom() <= left.top(),
                "{h}: the active tab {active:?} is in the bar, {above} to {}",
                left.top()
            );
        }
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
