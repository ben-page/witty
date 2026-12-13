//! The Overview overlay in the window: opening, closing and toggling it,
//! feeding it server messages and keys, preparing and drawing it (a sheet
//! over the whole window, or all of an empty window under its menu bar),
//! and carrying out what it asks for. The overlay never changes
//! pane geometry, so nothing here sends `Scroll`, `Mouse` or `Resize`: a
//! preview never resizes the terminal it shows.

use std::time::Instant;

use egui::Rect;
use jetty_core::grid_dims;
use jetty_protocol::{OverviewRequest, OverviewView, TermUpdate, TerminalId};
use jetty_render::{GridView, RenderResources};

use super::empty_window::{CloseStep, Toggle};
use super::ime::ImeTarget;
use super::raise::Bring;
use super::{ClientApp, Confirmed, Dialog, PasteFrom, WindowTarget};
use crate::chrome::color32;
use crate::command::Command;
use crate::key_mode::{InputOwner, Over};
use crate::mirror::Mirror;
use crate::overview::OverviewFacts;
use crate::overview::dialogs::OverviewDialog;
use crate::overview::frame::{self, Look, OverlayRects};
use crate::overview::overlay::{Effect, OverviewState};
use crate::overview::preview::{PREVIEW_PAD, preview_key};
use crate::panes::grid_rect;
use crate::paste_check::PasteKind;
use crate::term_view::TermView;

/// Whether `ev` is the Escape key (pressed or released).
fn is_escape(ev: &egui::Event) -> bool {
    matches!(
        ev,
        egui::Event::Key {
            key: egui::Key::Escape,
            ..
        }
    )
}

impl ClientApp {
    /// Opens the overlay for `request` with the remembered layout (grouping
    /// and folds, shared by every window) and the filter and search it had
    /// when last closed in this window; already open, a Quit and End
    /// Everything request raises its list there.
    pub(super) fn open_overview(&mut self, request: OverviewRequest) {
        if let Some(ov) = &mut self.overview {
            ov.request(request);
        } else {
            let mut ov = OverviewState::new(
                request,
                self.key_target(),
                &self.bindings,
                self.overview_list.clone(),
            );
            ov.set_home(self.profiles.home.clone());
            ov.set_homes(self.workspace_list());
            ov.set_layout(self.client_state.overview);
            ov.set_own(self.mirror.workspace_terms());
            self.overview = Some(ov);
        }
        self.refresh_overview();
        self.ctx.request_repaint();
    }

    /// Closes the overlay: the subscription and the preview stop, the
    /// preview's GPU state goes, and the window keeps its grouping, filter
    /// and search for the next opening. (In a window with no workspace
    /// closing the overlay closes the window instead: see `close_overlay`.)
    pub(super) fn close_overview(&mut self) {
        let Some(ov) = self.overview.take() else {
            return;
        };
        self.overview_list = ov.list_options();
        // Its updates still in flight are dropped, not kept as a stray copy
        // (only while the window has a workspace: see
        // `Mirror::update_route`). A dropped update the window later needs,
        // such as the first full one of a terminal that joins its workspace,
        // is healed by the full update the server sends for the `Resize` of
        // the new pane.
        if let Some(t) = ov.streamed() {
            self.mirror.stop_preview(t);
        }
        for m in OverviewState::closing() {
            self.send(m);
        }
        self.removed.push(preview_key());
        self.ctx.request_repaint();
    }

    /// A reconnect: the new connection never subscribed (the mirror's
    /// stopped previews went with the old one), so the overlay goes without
    /// a message; the window keeps its grouping, filter and search, and the
    /// preview's GPU state goes.
    pub(super) fn forget_overview_on_reconnect(&mut self) {
        if let Some(ov) = self.overview.take() {
            self.overview_list = ov.list_options();
            self.removed.push(preview_key());
        }
    }

    /// The Overview's command (`Command::OpenOverview`: Workspace menu,
    /// palette, shortcut): opens or closes the overlay here, with no round
    /// trip to the server. Closing it in a window with no workspace closes
    /// the window.
    pub(super) fn toggle_overview(&mut self) {
        match self.empty.toggle(self.overview.is_some()) {
            Toggle::Open(request) => self.open_overview(request),
            Toggle::Close(step) => self.apply_close(step),
        }
    }

    /// Closes the overlay, or the window when the overlay is all it shows
    /// (`after_attach`: a workspace was chosen in the same step, so the
    /// overlay waits for its view).
    pub(super) fn close_overlay(&mut self, after_attach: bool) {
        let step = self.empty.close_step(after_attach);
        self.apply_close(step);
    }

    fn apply_close(&mut self, step: CloseStep) {
        match step {
            CloseStep::Overlay => self.close_overview(),
            CloseStep::Window => self.close_empty_window(),
            CloseStep::WhenAttached => {}
        }
    }

    /// Takes a view from the server (a late one after closing is dropped).
    pub(super) fn overview_view(&mut self, view: OverviewView) {
        if let Some(ov) = &mut self.overview {
            ov.set_view(view);
        }
    }

    /// Whether `term` is in this window's workspace (a tab or the scratch
    /// terminal).
    pub(super) fn in_workspace(&self, term: TerminalId) -> bool {
        self.mirror.in_workspace(term)
    }

    /// Applies an update routed to the preview.
    pub(super) fn apply_preview(&mut self, u: &TermUpdate) {
        if let Some(ov) = &mut self.overview {
            ov.apply_preview(u);
        }
    }

    /// The workspace view changed (the mirror forgot the stopped previews):
    /// the rows rebuild, a streamed terminal that just joined this workspace
    /// keeps its live screen (its updates now go to the window's own copy),
    /// and the preview takes the window's own terminals (see
    /// [`OverviewState::set_own`]).
    pub(super) fn overview_workspace_changed(&mut self) {
        let Some(t) = self.overview.as_ref().map(OverviewState::streamed) else {
            return;
        };
        let joined = t.filter(|t| self.in_workspace(*t));
        let Some(ov) = &mut self.overview else { return };
        ov.invalidate();
        if let Some(t) = joined
            && let Some(v) = ov.take_streamed_screen()
        {
            // The live screen wins over any copy the window made.
            self.mirror.adopt_term(t, v);
        }
        ov.set_own(self.mirror.workspace_terms());
        // The screen the preview paints may have changed (streamed to own or
        // back): a preedit leaves the old one and is drawn into the new.
        self.ime_preview_screen_changed();
    }

    /// Whether the previewed `term` has bracketed paste on: its screen as
    /// the overlay shows it (see [`OverviewState::screen`]); off with none.
    pub(super) fn previewed_bracketed(&self, term: TerminalId) -> bool {
        let own = Self::own_screen(&self.mirror, term);
        self.overview
            .as_ref()
            .and_then(|ov| ov.screen(own))
            .is_some_and(|v| v.modes.bracketed_paste)
    }

    /// The terminal the open Overview previews.
    pub(super) fn previewed(&self) -> Option<TerminalId> {
        self.overview.as_ref().map(OverviewState::preview)?.term()
    }

    /// The window's own copy of `term`, only while it is in this workspace
    /// (a copy of any other terminal would be stale). An associated function of
    /// the mirror, so the overlay can be borrowed mutably beside it.
    pub(super) fn own_screen(mirror: &Mirror, term: TerminalId) -> Option<&TermView> {
        if mirror.in_workspace(term) {
            mirror.term(term)
        } else {
            None
        }
    }

    /// The screen the preview paints for `term`, to draw the input
    /// method's preedit into: the window's own copy while `term` is in its
    /// workspace and the window has one, else the streamed screen (the rule
    /// of [`OverviewState::screen`]). An associated function, so the input
    /// method's state can be borrowed beside it.
    pub(super) fn previewed_screen_mut<'a>(
        mirror: &'a mut Mirror,
        overview: Option<&'a mut OverviewState>,
        term: TerminalId,
    ) -> Option<&'a mut TermView> {
        if Self::own_screen(mirror, term).is_some() {
            return mirror.term_mut(term);
        }
        overview?.streamed_screen_mut(term)
    }

    /// Rebuilds the rows if their inputs changed and carries out what that
    /// asks for (a new `Preview`, a waiting dialog). Cheap when nothing
    /// changed; runs every `logic`.
    pub(super) fn refresh_overview(&mut self) {
        let mine = self.mirror.workspace().map(|w| w.id);
        let (now, hidden) = self
            .ctx
            .input(|i| (i.time, i.viewport().visible() == Some(false)));
        let Some(ov) = &mut self.overview else { return };
        if hidden {
            // A hidden window runs only `logic`, whose clock stands still
            // (egui's `run_logic`): the hold would never end, and its timed
            // repaint would wake the window over and over.
            ov.release_rows();
        } else if let Some(left) = ov.rows_held(now) {
            // A rebuild a click sequence holds runs when it ends, without
            // input.
            self.ctx.request_repaint_after(left);
        }
        if ov.refresh(self.mirror.closed(), mine) {
            // A change made while drawing (a click) shows next frame.
            self.ctx.request_repaint();
        }
        self.overview_effects();
    }

    /// `MarkSeen` for the previewed terminal once it has been on screen for
    /// the dwell while the window has focus, or was typed into; the panes
    /// under the overlay are not in view. A running dwell repaints when it
    /// ends, so the mark goes out without input. `now` is the frame's time.
    pub(super) fn overview_seen(&mut self, window_focused: bool, now: Instant) {
        let Some(ov) = &mut self.overview else { return };
        let msgs = ov.seen(window_focused, now);
        if let Some(left) = ov.dwell_left(now) {
            self.ctx.request_repaint_after(left);
        }
        for m in msgs {
            self.send(m);
        }
    }

    /// What the Overview needs from the window at this call, from the sources
    /// [`WindowFacts`](crate::command::WindowFacts) reads (without building it,
    /// which walks the tabs).
    pub(super) fn overview_facts(&self) -> OverviewFacts {
        OverviewFacts {
            has_workspace: self.has_workspace(),
            window_mode: self.settings.get().workspaces.window_mode,
        }
    }

    /// Gives this frame's units (a key press with its text) to whoever
    /// owns the input under the Overview, asking [`Self::input_owner`] per
    /// unit: menu mode over the Overview takes its keys; with the Overview
    /// the owner, menu mode sees only the chords that enter it (an Alt tap,
    /// Alt+letter, as in the window's own key pass), then the input method
    /// (its events, and keys while a preedit shows), then the overlay takes
    /// the unit. Any other owner (the overlay closed, a dialog opened) ends
    /// the frame's routing. Escape with a popup open (the Show menu) only
    /// closes the popup: egui does that when it draws it.
    pub(super) fn overview_keys(&mut self) {
        let events = self.take_events();
        let facts = self.overview_facts();
        let popup_open = egui::Popup::is_any_open(&self.ctx);
        debug_assert!(
            crate::key_units::covers(&self.units, &events),
            "`tag_keys` pairs this frame's events"
        );
        for i in 0..self.units.len() {
            // `units` are `events`' (paired by `tag_keys`). A release build that broke that would skip the unit, not
            // panic.
            let Some(unit) = self.units[i].unit(&events) else {
                continue;
            };
            let owner = self.input_owner();
            if !matches!(
                owner,
                InputOwner::Menu(Over::Overview) | InputOwner::Overview
            ) {
                break;
            }
            if popup_open && is_escape(unit.event) {
                continue;
            }
            // Menu mode's keys while it owns the input; under the Overview,
            // only the chords that enter it (off, it takes nothing else).
            if self.menu_mode_event(&unit) {
                continue;
            }
            // The input method's events (typed into the search box while
            // the keys are there), and keys while a preedit shows.
            if self.ime_event(&unit) {
                continue;
            }
            if let Some(ov) = &mut self.overview {
                ov.key(&unit, &mut self.key_tags, facts);
            }
            self.overview_effects();
        }
        if let Some(ov) = &mut self.overview {
            ov.finish_keys(&mut self.key_tags);
        }
        self.overview_effects();
        self.put_back_events(events);
        // A filter or fold changed by a key shows in this frame's drawing.
        self.refresh_overview();
    }

    /// The overlay's layout and the preview's grid rect (snapped like a
    /// pane's), for the whole window `window` and the pane area `area`.
    pub(super) fn overview_layout(&self, window: Rect, area: Rect) -> Option<(OverlayRects, Rect)> {
        self.overview.as_ref()?;
        let rects = frame::layout(window, area, self.has_workspace());
        let inset = PREVIEW_PAD - crate::panes::PANE_PAD;
        Some((rects, grid_rect(rects.preview.shrink(inset), self.ppp)))
    }

    /// The grid size `(cols, rows)` that fits the preview's grid rect
    /// `grid`: the most of the terminal the preview shows.
    pub(super) fn preview_fit(&self, grid: Rect) -> (u16, u16) {
        let core = jetty_core::Rect {
            x: 0.0,
            y: 0.0,
            w: grid.width() * self.ppp,
            h: grid.height() * self.ppp,
        };
        grid_dims(core, self.cell_px.0, self.cell_px.1)
    }

    /// Copies the part of the previewed grid that fits `grid` and prepares
    /// it for drawing (under its own renderer key).
    pub(super) fn prepare_overview(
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
    /// paints (see [`OverviewState::screen`]); `None` with nothing to show.
    pub(super) fn preview_grid(&mut self, grid: Rect) -> Option<&mut GridView> {
        let term = self.previewed()?;
        let fit = self.preview_fit(grid);
        let own = Self::own_screen(&self.mirror, term);
        self.overview.as_mut()?.sync_shown(own, fit)
    }

    /// Draws the overlay, then applies what the pointer did, repainting so
    /// a change shows without further input, and carries out its effects.
    pub(super) fn draw_overview(&mut self, rects: &OverlayRects, grid: Rect) {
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
        let Some(ov) = &mut self.overview else { return };
        ov.set_lines(rows, rects.list.width());
        let f = frame::draw(
            &self.ctx,
            ov,
            rects,
            has_screen.then_some(grid),
            &look,
            preedit,
        );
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

    /// Saves the open overlay's layout when the user changed it (the
    /// grouping or a Quiet or Recently closed fold), so the next window opens
    /// with it.
    fn remember_overview_layout(&mut self) {
        let Some(layout) = self.overview.as_ref().map(OverviewState::layout) else {
            return;
        };
        self.keep_overview_layout(layout);
    }

    /// Carries out the overlay's effects, then shows its dialog when no
    /// other dialog is open.
    fn overview_effects(&mut self) {
        self.remember_overview_layout();
        let effects = self
            .overview
            .as_mut()
            .map_or_else(Vec::new, OverviewState::take_effects);
        // `AttachHere` then `Close`: the overlay waits for the new view.
        let mut attached = false;
        for e in effects {
            match e {
                Effect::Send(m) => self.send(m),
                Effect::Close => self.close_overlay(attached),
                Effect::RunAction(a) => self.run_action(a),
                Effect::RequestPaste => self
                    .ctx
                    .send_viewport_cmd(egui::ViewportCommand::RequestPaste),
                Effect::Paste { term, text } => {
                    self.paste_from(term, &text, PasteKind::Plain, PasteFrom::OverviewPreview);
                }
                Effect::Notice(text) => self.show_notice(text),
                Effect::Reveal(term) => self.reveal_with_token(Bring::Terminal(term)),
                Effect::RaiseWorkspace(ws) => self.reveal_with_token(Bring::Workspace(ws)),
                Effect::AttachHere(to) => {
                    attached = true;
                    self.attach_here(to);
                }
                Effect::Launch(target) => {
                    // Single window mode shows a detached workspace here
                    // instead: the Overview closes, as for this window's own.
                    let here = self.single_window() && matches!(target, WindowTarget::Workspace(_));
                    self.queue_launch(target);
                    if here {
                        self.close_overlay(attached);
                    }
                }
                Effect::CloseWindow => self.close_after_reveal(),
                Effect::StreamStopped(t) => self.mirror.stop_preview(t),
            }
        }
        self.show_overview_dialog();
    }

    /// Shows the overlay's dialog as one of the window's own (so the rename,
    /// confirmation and re-run dialogs are the existing ones). Taken from
    /// the overlay either way: refused while a dialog is open, it is
    /// dropped, never shown later out of context.
    pub(super) fn show_overview_dialog(&mut self) {
        let Some(d) = self.overview.as_mut().and_then(OverviewState::take_dialog) else {
            return;
        };
        let d = match d {
            OverviewDialog::ConfirmEnd { text, then } => Dialog::Confirm {
                text,
                ok: crate::end_workspace::ok_label(&then),
                then: Confirmed::Send(vec![then]),
            },
            OverviewDialog::Rename { tab, title } => Dialog::Rename { tab, text: title },
            OverviewDialog::QuitAll { text } => Dialog::Confirm {
                text,
                ok: "Quit and End Everything",
                then: Confirmed::QuitAll,
            },
            OverviewDialog::Reopen(session) => {
                self.run(Command::ReopenClosed(session));
                return;
            }
        };
        self.open_dialog(d);
    }
}
