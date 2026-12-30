//! Moving tabs between windows: "Move Tab to New Window", "Move to New
//! Window" for one terminal, and a tab dragged out of one window and dropped
//! on another.
//!
//! Wayland gives no global pointer position, so the source window cannot
//! tell where a tab was dropped. It reports the drop; the router offers the
//! tab to every other window, and the first valid claim within
//! `Intervals::drop_claim` takes it. With no claim the tab opens in a new
//! window, as "Move Tab to New Window" does.

use std::time::Instant;

use witty_core::{Effect, TabId, TerminalId, WindowId, WorkspaceDest};
use witty_protocol::ServerMsg;

use super::Router;
use super::commands::index_of;

/// Told to the source window when a claim of its only tab is refused because
/// the move would end its busy scratch terminal.
const SCRATCH_BUSY_REFUSAL: &str =
    "The scratch terminal is running a program; close it or promote it to a tab first.";

impl Router {
    /// The last tab takes its workspace away. Protect a running scratch program on every move.
    pub(super) fn busy_scratch_blocks_move(
        &mut self,
        from: WindowId,
        src: witty_core::WorkspaceId,
        tab: TabId,
    ) -> bool {
        let scratch = self
            .model
            .workspace(src)
            .and_then(|wk| wk.closing_tabs(&[tab]).scratch);
        if scratch.is_some_and(|s| self.running_now(s)) {
            self.connections
                .send(from, ServerMsg::notice(SCRATCH_BUSY_REFUSAL));
            return true;
        }
        self.observe_cwds(scratch.as_slice());
        false
    }

    /// Quit All from window `w`: ends every terminal (sessions go to Recently
    /// closed) and closes every window.
    pub(super) fn quit_all(&mut self, w: WindowId) -> Vec<Effect> {
        tracing::info!(window = w.get(), "quit all requested");
        self.quit_all_clearing()
    }

    /// Moves `tab` out of whichever workspace holds it (the requester's own,
    /// or any from the Overview) into a new detached workspace and tells
    /// requester `w` to open a window for it ([`open_window`](Self::open_window));
    /// in single window mode nothing opens a second window, so the tab stays
    /// there, `w` stays where it is and is told so (ADR-0031). Nothing happens
    /// when `tab` is unknown or its workspace's only tab.
    pub(super) fn move_tab_to_new_window(&mut self, w: WindowId, tab: TabId) {
        if self.refuse_detach(w) {
            return;
        }
        let Some(ws) = self.model.workspace_of_tab(tab) else {
            return;
        };
        if self.model.workspace(ws).is_none_or(|wk| wk.tabs.len() < 2) {
            return;
        }
        let Some((new, fx)) = self
            .model
            .move_tab_to(ws, tab, WorkspaceDest::New, self.now.unix)
        else {
            return;
        };
        self.apply(fx);
        self.open_window(w, new, None);
    }

    /// Moves live terminal `t`, in whichever workspace holds it, into a new
    /// detached workspace (alone in its tab, the tab goes; from a split, it
    /// becomes the new workspace's only tab) and tells requester `w` to open
    /// a window for it ([`open_window`](Self::open_window)), in every window
    /// mode but single, where it stays detached and `w` is told so (ADR-0031).
    /// The scratch terminal or its workspace's only terminal changes nothing.
    pub(super) fn move_terminal_to_new_window(&mut self, w: WindowId, t: TerminalId) {
        if self.refuse_detach(w) {
            return;
        }
        if !self.terminals.contains(t) {
            return;
        }
        let Some((new, fx)) =
            self.model
                .move_terminal_to_workspace(t, WorkspaceDest::New, self.now.unix)
        else {
            return;
        };
        // It goes out of view: note its folder now.
        self.observe_cwds(&[t]);
        self.apply(fx);
        self.open_window(w, new, None);
    }

    /// Window `w` released `tab` outside itself: offers it to every other
    /// window, replacing any drop still pending. With no other window it
    /// resolves at once. Ignored unless `tab` is in `w`'s workspace.
    pub(super) fn drop_tab_outside(&mut self, w: WindowId, tab: TabId) {
        let owned = self
            .connections
            .workspace_of(w)
            .and_then(|ws| self.model.workspace(ws))
            .is_some_and(|wk| wk.tabs.iter().any(|t| t.id == tab));
        if !owned {
            return;
        }
        let others: Vec<WindowId> = self
            .connections
            .window_ids()
            .into_iter()
            .filter(|o| *o != w)
            .collect();
        if others.is_empty() {
            self.tab_drop.cancel_from(w);
            self.move_tab_to_new_window(w, tab);
            return;
        }
        self.tab_drop.offer(tab, w, self.now.at);
        for o in others {
            self.connections
                .send(o, ServerMsg::TabDropOffered { tab: tab.into() });
        }
    }

    /// Window `w` takes the pending dropped `tab` at `index` (`None`
    /// appends). Counts only for the pending tab, from a window other than
    /// its source, before the deadline, while the source is attached.
    ///
    /// Refused when the move would retire the source's workspace (`tab` is
    /// its only tab) while its scratch terminal runs a program: the source
    /// keeps the tab and is told [`SCRATCH_BUSY_REFUSAL`].
    pub(super) fn claim_dropped_tab(&mut self, w: WindowId, tab: TabId, index: Option<u32>) {
        let Some(dst) = self.connections.workspace_of(w) else {
            return;
        };
        // The claim consumes the offer first; an overflowed source's offer is
        // otherwise cancelled at the turn's detach point.
        let Some(from) = self.tab_drop.claim(w, tab, self.now.at) else {
            return;
        };
        let Some(src) = self.connections.workspace_of(from) else {
            return;
        };
        if self.busy_scratch_blocks_move(from, src, tab) {
            return;
        }
        let index = index.map(index_of);
        let fx = self
            .model
            .move_tab_to_workspace(src, tab, dst, index, self.now.unix);
        self.apply(fx);
    }

    /// When the router must next wake: at `next_poll`, or sooner when a
    /// pending drop, a re-run, a tab's placement wait, a status timer, a
    /// paced view's or the paced Overview's interval, an upgrade's bound, a
    /// notice held for the user's keys or the wait for the relaunched windows expires.
    pub(super) fn next_wake(&self, next_poll: Instant) -> Instant {
        let wake = self
            .tab_drop
            .deadline()
            .map_or(next_poll, |d| d.min(next_poll));
        let wake = self.next_rerun_wake().map_or(wake, |d| d.min(wake));
        let wake = self.next_placement().map_or(wake, |d| d.min(wake));
        let wake = self.clipboard.deadline().map_or(wake, |d| d.min(wake));
        let wake = self.git.deadline().map_or(wake, |d| d.min(wake));
        let wake = self.hosting.deadline().map_or(wake, |d| d.min(wake));
        let wake = self.layouts.deadline().map_or(wake, |d| d.min(wake));
        let wake = self.view_pace.deadline().map_or(wake, |d| d.min(wake));
        let wake = self.overview.deadline().map_or(wake, |d| d.min(wake));
        let wake = self.messages_deadline().map_or(wake, |d| d.min(wake));
        let wake = self.takeover.deadline().map_or(wake, |d| d.min(wake));
        let wake = self
            .reattach
            .as_ref()
            .map_or(wake, |r| r.deadline().min(wake));
        self.status.wake().map_or(wake, |d| d.min(wake))
    }

    /// Resolves a pending drop whose deadline passed unclaimed: the tab
    /// opens in a new window if its source keeps a tab; otherwise nothing.
    pub(super) fn expire_drop(&mut self) {
        if let Some((from, tab)) = self.tab_drop.expired(self.now.at) {
            self.move_tab_to_new_window(from, tab);
        }
    }

    /// Window `w` left: a drop from it is cancelled.
    pub(super) fn cancel_drop_from(&mut self, w: WindowId) {
        self.tab_drop.cancel_from(w);
    }
}

#[cfg(test)]
mod tests;
