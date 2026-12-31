//! A window's workspace view sent at once, and what follows from what it shows: the status engines' visibility,
//! damage routing, the session's streamed terminals and its busy flags (the paced views are `paced_refresh`).

use witty_core::{TerminalId, WindowId, WorkspaceId};
use witty_protocol::{MAX_WORKSPACE_TABS, ServerMsg, WireName};

use super::Router;
use super::connections::{Connection, Role, VisibilityChange};
use super::view_pace::ViewCause;
use crate::view::{StatusParts, ViewInputs, tab_title, workspace_view};

impl Router {
    /// Sends workspace `ws`'s view to the client showing it and updates what
    /// that client sees. A workspace removed meanwhile is skipped.
    pub(super) fn refresh(&mut self, ws: WorkspaceId) {
        self.refresh_by(ws, ViewCause::Immediate);
    }

    /// [`refresh`](Self::refresh) for a view `cause`d: one caused by
    /// terminal output marks the Overview stale from output, so it is paced
    /// as the view is.
    pub(super) fn refresh_by(&mut self, ws: WorkspaceId, cause: ViewCause) {
        if self
            .starts
            .active
            .and_then(|id| self.model.workspace_of(id))
            == Some(ws)
        {
            // A Sync in another window flushes paced views while the model
            // still names a starting terminal. Its own view follows the start.
            return;
        }
        let changed = self.send_view(ws, cause);
        // After the view: the window refreshed is not refreshed twice, and
        // the others hear of a status its visibility change fired.
        // No test observes this call (the window's own view already carries the
        // status); it stays for consistency with the other `publish_shown` callers.
        self.status_changed(&changed, ViewCause::Immediate);
    }

    /// The view of [`refresh_by`](Self::refresh_by), without the statuses
    /// its visibility change fired: those terminals are returned for the
    /// caller to pass to `status_changed`.
    fn send_view(&mut self, ws: WorkspaceId, cause: ViewCause) -> Vec<TerminalId> {
        // Titles that follow a folder change through here without `apply`.
        self.overview.mark_stale_by(cause);
        let Some(wk) = self.model.workspace(ws) else {
            return Vec::new();
        };
        let Some(w) = wk.shown_in else {
            return Vec::new();
        };
        // The active tab's terminals, plus the scratch while it is shown.
        let mut visible = wk
            .tabs
            .get(wk.active_tab)
            .map_or_default(witty_core::Tab::terminals);
        visible.extend(wk.scratch.iter().filter(|s| s.shown).map(|s| s.terminal));
        let Some(s) = self.connections.shows(w) else {
            return Vec::new();
        };
        let reshown = visible != s.visible();
        self.connections.set_visible(w, visible);
        let change = self.connections.sync_visibility(w);
        // Before the view, so a status timer this lets fire is in it.
        let changed = self.publish_shown(w, &change);
        // Before the view too: a terminal the view drops but the window
        // still previews is not consumed by it once the view can be written
        // (see `Terminals::route`).
        self.route_damage(w, &change);
        let (Some(wk), Some(c)) = (self.model.workspace(ws), self.connections.get_mut(w)) else {
            self.show_streamed(w, &change);
            return changed;
        };
        let Connection {
            link,
            role: Role::Window(s),
            ..
        } = c
        else {
            self.show_streamed(w, &change);
            return changed;
        };
        let terminals = &self.terminals;
        let inputs = ViewInputs {
            status: self.status.board(),
            messages: &self.messages.views,
        };
        let view = workspace_view(wk, &self.model, &inputs);
        s.titles = view.tabs.iter().map(|t| t.title.clone()).collect();
        s.sent_status = StatusParts::of(&view);
        link.out.msg(ServerMsg::Workspace(view));
        let terms = wk.terminals();
        let entered: Vec<TerminalId> = terms
            .iter()
            .filter(|t| !s.terms.contains(t))
            .copied()
            .collect();
        // With the list that lets the window's commands reach them. Every terminal of the view, not only those that
        // entered: a move sends both its windows a view, so one that left and came back should have entered, but that
        // rests on each way to move one saying so. Were a view missed, the window's ops would be dropped for as long as
        // it has the terminal.
        for t in &terms {
            terminals.held_by(*t, w);
        }
        s.terms = terms;
        self.view_sent(w);
        self.show_streamed(w, &change);
        // After the view, so the window knows the terminals first (and
        // before their first full update).
        self.terminals_entered(w, &entered);
        if reshown {
            self.poll_busy(w);
        }
        changed
    }

    /// Tells the status engines what connection `w` stopped and started
    /// counting as shown (see `connections::shown_set`). Returns the
    /// terminals whose status, message or title changed (a timer that
    /// fired while they were hidden): the caller passes them to
    /// `status_changed` after its own view, so `w` is not refreshed twice.
    #[must_use]
    pub(super) fn publish_shown(
        &mut self,
        w: WindowId,
        change: &VisibilityChange,
    ) -> Vec<TerminalId> {
        let elsewhere = self.connections.shown_elsewhere(w);
        let sets = (&change.old.shown[..], &change.new.shown[..]);
        self.status.publish_visibility(elsewhere, sets, self.now.at)
    }

    /// Makes connection `w`'s session stream what `change` gives, with its
    /// preview only (when only previewed) in full (see
    /// `connections::streamed_set`). Statuses are the caller's
    /// ([`publish_shown`](Self::publish_shown)).
    pub(super) fn stream(&mut self, w: WindowId, change: &VisibilityChange) {
        self.route_damage(w, change);
        self.show_streamed(w, change);
    }

    /// The damage routing half of [`stream`](Self::stream)
    /// (`Terminals::route`).
    pub(super) fn route_damage(&self, w: WindowId, change: &VisibilityChange) {
        if !change.restreams() {
            return;
        }
        let Some(c) = self.connections.get(w) else {
            return;
        };
        self.terminals.route(
            &c.link,
            (&change.old.streamed, &change.new.streamed),
            change.new.preview_only,
        );
    }

    /// The session half of [`stream`](Self::stream) (`Terminals::show`),
    /// after [`route_damage`](Self::route_damage). A window whose queue
    /// refuses it is marked overflowed.
    pub(super) fn show_streamed(&mut self, w: WindowId, change: &VisibilityChange) {
        if !change.restreams() {
            return;
        }
        let Some(c) = self.connections.get(w) else {
            return;
        };
        if !self.terminals.show(&c.link, &change.new.streamed) {
            self.connections.mark_overflowed(w);
        }
    }

    /// Sends `ForegroundBusy` for every terminal in client `w`'s workspace
    /// (all tabs, so closing a background tab can ask first) whose state
    /// changed or was never sent. A window whose queue refuses one is marked
    /// overflowed.
    pub(super) fn poll_busy(&mut self, w: WindowId) {
        let flags: Vec<(TerminalId, bool)> = self
            .connections
            .terms_of(w)
            .into_iter()
            .filter(|t| self.terminals.contains(*t))
            .map(|t| (t, self.running(t)))
            .collect();
        let Some(Connection {
            link,
            role: Role::Window(s),
            ..
        }) = self.connections.get_mut(w)
        else {
            return;
        };
        let mut overflowed = false;
        for (t, busy) in flags {
            if s.busy.insert(t, busy) != Some(busy) {
                let msg = ServerMsg::ForegroundBusy {
                    term: t.into(),
                    busy,
                };
                if !link.out.msg(msg) {
                    overflowed = true;
                    break;
                }
            }
        }
        let terms = &s.terms;
        s.busy.retain(|t, _| terms.contains(t));
        link.out.retain_busy(terms);
        if overflowed {
            self.connections.mark_overflowed(w);
        }
    }

    /// Every `busy_poll`: busy flags, tab titles that follow a folder only
    /// the OS knows (a shell without OSC 7 changing directory), and the titles
    /// and folders of panes that name no tab.
    pub(super) fn poll_busy_all(&mut self) {
        for w in self.connections.window_ids() {
            self.poll_busy(w);
            // One look (see `observe_unshown_cwds`) per terminal not reporting OSC 7, per poll.
            let terms = self.connections.terms_of(w);
            self.observe_cwds(&terms);
            if self.titles_changed(w)
                && let Some(ws) = self.connections.workspace_of(w)
            {
                self.refresh(ws);
            }
        }
    }

    /// Whether client `w`'s tab titles, or the title or folder of any of its terminals (a tab's tooltip lists every
    /// pane), differ from the last view it was sent.
    pub(super) fn titles_changed(&self, w: WindowId) -> bool {
        let Some(c) = self.connections.shows(w) else {
            return false;
        };
        let Some(wk) = self.model.workspace(c.workspace) else {
            return false;
        };
        let inputs = ViewInputs {
            status: self.status.board(),
            messages: &self.messages.views,
        };
        // As the view sends them: at most `MAX_WORKSPACE_TABS` tabs, each title cut.
        wk.tabs.len().min(MAX_WORKSPACE_TABS) != c.titles.len()
            || wk.tabs.iter().zip(&c.titles).any(|(tab, title)| {
                WireName::cut(tab_title(tab, wk, &self.model, &inputs)) != *title
            })
            || c.sent_status
                .terminals_differ(&wk.terminals(), &self.model, &inputs)
    }
}

#[cfg(test)]
mod tests;
