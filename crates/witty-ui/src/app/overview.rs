//! The Overview overlay in the window: opening, closing and toggling it,
//! and feeding it server messages and keys. `draw` prepares and draws it (a
//! sheet over the whole window, or all of an empty window under its menu
//! bar); `effects` carries out what it asks for. The overlay never changes
//! pane geometry, so nothing here sends `Mouse`; the only `Resize` is the one
//! before a key, text or paste typed into the preview (never from looking).
//! Its only scroll is typing's: typed into
//! the preview, a terminal of this window's workspace returns to the live
//! screen, as typed into its pane.

use std::time::Instant;

use witty_protocol::{ClientMsg, OverviewRequest, OverviewView, TermUpdate, TerminalId};

use super::ClientApp;
use super::empty_window::{CloseStep, Toggle};
use crate::key_mode::{InputOwner, Over};
use crate::mirror::Mirror;
use crate::overview::OverviewFacts;
use crate::overview::overlay::OverviewState;
use crate::overview::preview::preview_key;
use crate::term_view::TermView;

mod draw;
mod effects;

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
        self.stop_broadcast();
        if let Some(ov) = &mut self.overview {
            ov.request(request);
        } else {
            let mut ov = OverviewState::new(
                request,
                self.key_target(),
                &self.bindings,
                self.witty_mode,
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
        let Some(mut ov) = self.overview.take() else {
            return;
        };
        if let Some((term, releases)) = ov.take_preview_input() {
            self.finish_preview(term, releases);
        }
        self.overview_list = ov.list_options();
        // Before `closing` tells the server nothing is previewed. Not for a
        // terminal in one of this focused window's panes: the window is in use
        // once the overlay is gone, and its pane takes the size back itself.
        let taken_back =
            |term| super::window_has_focus(&self.ctx) && self.mirror.pane(term).is_some();
        if let Some(m) = ov.give_back()
            && !matches!(m, ClientMsg::Resize { term, .. } if taken_back(term))
        {
            self.send(m);
        }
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
    }

    /// Whether the previewed `term` has bracketed paste on: as the window's own
    /// copy has it, else the streamed screen (see
    /// [`OverviewState::streamed_bracketed`]); off with neither, and while it is
    /// not known. The server always sends the updates of a terminal in a visible
    /// pane, but those of one in a background tab only while it is previewed: that
    /// one's copy counts only while the preview is
    /// [current](OverviewState::is_current).
    pub(super) fn previewed_bracketed(&self, term: TerminalId) -> bool {
        let ov = self.overview.as_ref();
        if let Some(own) = Self::own_screen(&self.mirror, term) {
            let known =
                self.mirror.pane(term).is_some() || ov.is_some_and(|ov| ov.is_current(term));
            return known && own.modes.bracketed_paste;
        }
        ov.is_some_and(|ov| ov.streamed_bracketed(term))
    }

    /// Sends `msg` about `term`, a pane's or the one the open Overview previews
    /// (see [`OverviewState::send_about`]).
    pub(super) fn send_about(&mut self, term: TerminalId, msg: ClientMsg) {
        let Some(ov) = &mut self.overview else {
            self.send(msg);
            return;
        };
        ov.send_about(term, msg);
        self.overview_effects();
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
        // Keep the current selection while messages are suppressed. The
        // latest view will rebuild the rows when an abort lifts the overlay.
        if self.upgrade.holds_input() {
            return;
        }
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
    /// under the overlay are not in view. Then its `Resize` to the box once
    /// the preview has rested on it, unless one of this window's panes shows
    /// it. A running dwell repaints when it ends, so the mark and the resize go
    /// out without input. `now` is the frame's time.
    pub(super) fn overview_seen(&mut self, window_focused: bool, now: Instant) {
        let in_panes = self
            .previewed()
            .is_some_and(|t| self.mirror.pane(t).is_some());
        let Some(ov) = &mut self.overview else { return };
        let msgs = ov.seen(window_focused, now);
        let resize = ov.rested(window_focused, in_panes, now);
        if let Some(left) = ov.dwell_left(now) {
            self.ctx.request_repaint_after(left);
        }
        for m in msgs.into_iter().chain(resize) {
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
    /// unit: menu mode over the Overview takes its keys (a Ctrl or Alt key
    /// leaves it and goes on to the overlay); with the Overview the owner,
    /// menu mode sees only the chords that enter it (an Alt tap, a menu
    /// chord the Overview does not keep: `OVERVIEW_KEPT` outside the
    /// preview, none in it), then the input method (its events, and keys
    /// while a preedit shows), then the overlay takes the unit. Any other
    /// owner (the overlay closed, a dialog opened) ends the frame's routing.
    /// Escape with a popup open (the Show menu) only closes the popup: egui
    /// does that when it draws it.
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
}
