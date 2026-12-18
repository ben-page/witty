//! Windows and moving tabs between them: opening a window the server asks
//! for (as a new client process, with an activation token so it gets
//! focus), reporting a tab dragged out and released outside this window,
//! and claiming a tab another window dropped when the pointer has just
//! entered this one (see [`crate::tab_drag`]). Every window this one asks
//! for goes through [`ClientApp::queue_launch`], which in single window mode
//! shows the target here instead. The launch queue and its exit flush are in
//! [`launch`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{DragAndDrop, Rect};
use witty_config::WindowMode;
use witty_protocol::{AttachTo, ClientMsg, TabId, TerminalId, WorkspaceId};

use super::command::wire_index;
use super::link_worker::{Job, Reply, WindowOpener};
use super::{ClientApp, WindowLaunch, WindowTarget};
use crate::tab_drag::{DropOffers, Release, classify_release, insert_index};
use crate::tabs::TabDrag;
use crate::token_wait::TOKEN_POLL;
use crate::workspaces::{WorkspaceOutcome, new_workspace};

pub(super) use launch::{
    LAUNCH_EXIT_WAIT, LaunchQueue, flush_launches, launch_notice, launch_step,
};
use launch::{flush_on_exit, log_launch_failure};

/// The window's side of opening windows and moving tabs between them.
#[derive(Default)]
pub(super) struct WindowsUi {
    launches: LaunchQueue,
    /// Launches handed to the link worker that it has not answered yet.
    in_flight: usize,
    drops: DropOffers,
    /// Where each tab was drawn in the last frame, in index order; filled
    /// by the tab bar, which keeps its capacity (no allocation per frame).
    tab_rects: Vec<Rect>,
    /// The tab bar's titles, widths and rows, reused across frames.
    tab_bar_cache: crate::tabs::TabBarCache,
    /// The id of the last `Sync` the window sent (see [`Self::next_sync`]).
    sync: u64,
}

impl WindowsUi {
    /// Lends the tab bar its buffers (where each tab was drawn, and its
    /// cache) while it draws, so the bar can borrow the whole window; moving
    /// them allocates nothing. [`Self::put_back_tab_bar`] returns them.
    pub(super) fn lend_tab_bar(&mut self) -> (Vec<Rect>, crate::tabs::TabBarCache) {
        (
            std::mem::take(&mut self.tab_rects),
            std::mem::take(&mut self.tab_bar_cache),
        )
    }

    /// Returns what [`Self::lend_tab_bar`] lent, as the bar left it.
    pub(super) fn put_back_tab_bar(&mut self, rects: Vec<Rect>, cache: crate::tabs::TabBarCache) {
        self.tab_rects = rects;
        self.tab_bar_cache = cache;
    }

    /// The id for the next `Sync` the window sends: one rising id for every
    /// `Sync` (after a `SelectTab`, after an empty window's attach), one more
    /// than the last. It never goes back, not even on a reconnect, so a
    /// `Synced` from an earlier connection carries an id below every barrier
    /// of this one and ends none of them.
    pub(super) fn next_sync(&mut self) -> u64 {
        self.sync = self.sync.saturating_add(1);
        self.sync
    }

    /// The window sent `SelectTab` for `tab`, then `Sync` with `id`: the tab
    /// bar's wheel steps from `tab` until the server's `Synced` (see
    /// [`crate::tabs::TabBarCache::select_tab_sent`]). Commands run only
    /// while the bar's cache is put back (the bar lends it out only for its
    /// own drawing, which runs none), so the bar reads it next frame.
    pub(super) fn select_tab_sent(&mut self, tab: TabId, id: u64) {
        self.tab_bar_cache.select_tab_sent(tab, id);
    }

    /// The server sent `Synced` with `id` (see
    /// [`crate::tabs::TabBarCache::synced`]). One connection serves one
    /// window (one `ClientApp`), so the barrier is this window's.
    pub(super) fn tab_synced(&mut self, id: u64) {
        self.tab_bar_cache.synced(id);
    }

    /// Forgets the tab bar's wheel pick: the window shows another workspace.
    pub(super) fn forget_tab_pick(&mut self) {
        self.tab_bar_cache.forget_pick();
    }

    /// The tab bar's wheel pick the server has not caught up with.
    #[cfg(test)]
    pub(super) fn unsynced_tab_pick(&self) -> Option<TabId> {
        self.tab_bar_cache.unsynced_pick()
    }

    /// Where each tab was drawn in the last frame, in index order.
    #[cfg(test)]
    pub(super) fn tab_rects(&self) -> &[Rect] {
        &self.tab_rects
    }

    /// The tab bar's cache as the last frame left it.
    #[cfg(test)]
    pub(super) fn tab_bar_cache(&self) -> &crate::tabs::TabBarCache {
        &self.tab_bar_cache
    }

    /// Queues a launch; it asks for its activation token once it is the
    /// oldest queued. Only [`ClientApp::queue_launch`] calls it.
    fn queue(&mut self, target: WindowTarget) {
        self.launches.push(target);
    }

    /// The oldest launch as it runs with `token`'s answer (it asks for one
    /// first).
    #[cfg(test)]
    pub(super) fn next_launch_for_test(&mut self, token: Option<String>) -> Option<WindowLaunch> {
        use crate::token_wait::{Answer, TokenWaiter};
        let now = Instant::now();
        self.launches.token_request(now);
        let answer = Answer::from(token.and_then(|t| witty_platform::ActivationToken::new(&t)));
        self.launches.poll(answer, now)
    }
}

impl ClientApp {
    /// The one way this window asks for another: New Window, New Workspace
    /// and opening a detached workspace in window mode, Move to New Window,
    /// the server's `OpenWindow` and `OpenOverview`. Queues the launch, which
    /// asks for an activation token once it is the oldest queued.
    ///
    /// After an aborted upgrade no second window opens (ADR-0037); a notice
    /// says so.
    ///
    /// In single window mode nothing opens a second window (ADR-0031): this
    /// window shows the target instead. A workspace is switched to
    /// (`SwitchWorkspace`), a new workspace starts here as switcher mode's
    /// New Workspace does (its tab in `cwd_from`'s folder, running the named
    /// profile or the default), and the Overview opens here.
    pub(super) fn queue_launch(&mut self, target: WindowTarget) {
        // Under an upgrade's overlay no window opens: it would find no server listening and start one, taking the
        // lock the new server needs.
        if self.upgrade.holds_input() {
            tracing::debug!(shows = ?target, "no new window during an upgrade");
            return;
        }
        if !self.single_window() {
            // After an aborted upgrade no window opens: its terminals would stay with the old build unseen.
            if self.upgrade.aborted() {
                tracing::debug!(shows = ?target, "no new window after an aborted upgrade");
                self.show_notice(crate::upgrade::NO_NEW_WINDOW);
                return;
            }
            self.windows.queue(target);
            self.ctx.request_repaint();
            return;
        }
        tracing::debug!(shows = ?target, "single window mode: shown here instead of a new window");
        match target {
            WindowTarget::Workspace(id) => self.send(ClientMsg::SwitchWorkspace {
                to: AttachTo::Workspace(id),
                launch: None,
            }),
            WindowTarget::NewWorkspace {
                cwd_from,
                profile,
                name,
            } => {
                let launch = match self
                    .profiles
                    .first_launch(self.settings.get(), profile.as_deref())
                {
                    Ok(launch) => launch,
                    Err(e) => return self.show_notice(super::not_launched(&e)),
                };
                if let WorkspaceOutcome::Send(msg) =
                    new_workspace(WindowMode::Single, cwd_from, launch, name)
                {
                    self.send(msg);
                }
            }
            WindowTarget::Overview { request } => self.open_overview(request),
        }
    }

    /// Whether this window is in single window mode (ADR-0031): nothing opens
    /// a second window.
    pub(super) fn single_window(&self) -> bool {
        !crate::command::opens_windows(self.settings.get().workspaces.window_mode)
    }

    /// New Window: a window on a new workspace whose tab starts in
    /// `cwd_from`'s folder and runs `profile` (`None`: the default).
    pub(super) fn new_window(&mut self, cwd_from: Option<TerminalId>, profile: Option<String>) {
        self.queue_launch(WindowTarget::NewWorkspace {
            cwd_from,
            profile,
            name: None,
        });
    }

    /// The server asked for a window on `workspace`.
    pub(super) fn queue_window(&mut self, workspace: WorkspaceId) {
        self.queue_launch(WindowTarget::Workspace(workspace));
    }

    /// Another window dropped `tab` outside itself.
    pub(super) fn tab_drop_offered(&mut self, tab: TabId) {
        tracing::debug!(?tab, "tab drop offered");
        self.windows.drops.on_offer(tab, Instant::now());
    }

    /// From `logic`: runs the oldest launch when its token arrives or after
    /// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) without one, then asks for the next launch's
    /// token (one request at a time), repainting every [`TOKEN_POLL`] while one waits. The token
    /// comes from the window's token source, sharing its one request with reveals ([`launch_step`]).
    pub(super) fn launch_windows(&mut self, frame: &mut eframe::Frame) {
        // A relaunch (an upgrade's) holds the token request until it runs.
        if self.relaunch_step(frame) {
            self.repaint_for_unsent_ask();
            return;
        }
        let now = Instant::now();
        if let Some(l) = launch_step(&mut self.windows.launches, &mut self.raise, frame, now) {
            self.open_launch(l);
        }
        self.repaint_for_unsent_ask();
        if !self.windows.launches.is_empty() {
            self.ctx.request_repaint_after(TOKEN_POLL);
        }
    }

    /// Opens the window `l` asks for: the link worker starts its process ([`Job::Launch`]), and a failure shows a
    /// notice when its reply arrives (`drain_link_worker`).
    fn open_launch(&mut self, l: WindowLaunch) {
        tracing::debug!(
            shows = ?l.target,
            token = l.activation_token.is_some(),
            "opening a window"
        );
        self.windows.in_flight += 1;
        self.link_worker.send(Job::Launch {
            open: WindowOpener(Arc::clone(&self.open_window)),
            launch: l,
        });
    }

    /// The link worker answered a launch: it is no longer awaited, and a failure is logged and handed back.
    pub(super) fn launch_answered(
        &mut self,
        shows: &WindowTarget,
        result: Result<(), String>,
    ) -> Result<(), String> {
        self.windows.in_flight = self.windows.in_flight.saturating_sub(1);
        result.inspect_err(|e| log_launch_failure(shows, e))
    }

    /// From `logic`: follows the pointer, and claims a tab another window dropped if the pointer has just entered
    /// this window, at the place in the tab bar under the pointer. The window then raises itself with a token of its
    /// own ([`Self::raise_after_claim`]): the pointer entering it is its latest input.
    pub(super) fn claim_dropped_tab(&mut self) {
        let now = Instant::now();
        let (pos, down) = self
            .ctx
            .input(|i| (i.pointer.latest_pos(), i.pointer.any_down()));
        let inside = pos.is_some_and(|p| self.ctx.content_rect().contains(p));
        self.windows.drops.on_pointer(inside, down, now);
        let Some(tab) = self.windows.drops.claim(now) else {
            return;
        };
        let index = pos.and_then(|p| insert_index(&self.windows.tab_rects, p));
        tracing::debug!(?tab, ?pos, ?index, "claiming a dropped tab");
        self.send(ClientMsg::ClaimDroppedTab {
            tab,
            index: index.map(wire_index),
        });
        self.raise_after_claim();
    }

    /// From `chrome`, after the tab bar (which has taken the drag payload if
    /// the tab was dropped on it, and placed the tab by
    /// [`insert_index`], as [`Self::claim_dropped_tab`] places a tab from
    /// another window): in the frame a dragged tab is released, a release
    /// outside the window offers it to the other windows. `tab_bar` is where
    /// the bar was drawn.
    pub(super) fn tab_bar_drawn(&mut self, tab_bar: Rect) {
        let Some(drag) = DragAndDrop::payload::<TabDrag>(&self.ctx) else {
            return;
        };
        let (released, pos) = self
            .ctx
            .input(|i| (i.pointer.primary_released(), i.pointer.latest_pos()));
        if !released {
            return;
        }
        let release = classify_release(pos, self.ctx.content_rect(), tab_bar);
        tracing::debug!(tab = ?drag.tab, ?pos, ?release, "dragged tab released");
        if release == Release::Outside {
            self.move_reviewed_tab(ClientMsg::DropTabOutside { tab: drag.tab });
        }
    }

    /// From `on_exit`, after the window told the server it goes: opens every window this one asked for, so a tab
    /// moved to a new window is not left in a detached workspace (unless [`flush_on_exit`] says otherwise). First it
    /// waits, up to `bound` ([`LAUNCH_EXIT_WAIT`] from `on_exit`), for the launches already handed to the link worker
    /// (the older ones); then it opens those still waiting for their token on this, the exiting thread, not the
    /// worker. Both because the process's exit would end the worker before it ran them (see [`flush_launches`]).
    /// Oldest first either way. The replies taken meanwhile show no notice (no frame follows): a failed launch is
    /// logged, and any other reply is dropped.
    ///
    /// Deliberate: a quitting window, one whose server said it exits ([`server_exiting`](Self::server_exiting):
    /// another window's Quit All, a shutdown), or one whose server is gone or never answered, neither waits nor opens
    /// any ([`flush_on_exit`]): an ending server's launch would only start a fresh one for a workspace that no longer
    /// exists (#85), and a gone server's ids mean nothing to the next one.
    pub(super) fn flush_launches(&mut self, bound: Duration) {
        let ending = self.life.quitting() || self.server_exiting();
        if !flush_on_exit(ending, self.conn_state().as_ref()) {
            return;
        }
        self.await_launches(bound);
        flush_launches(&self.open_window, &mut self.windows.launches);
    }

    /// Whether this window's server said it exits (`ServerMsg::Exiting`, before it closed any window): kept by the
    /// connection ([`Connection::server_exiting`](crate::Connection::server_exiting)); false with none.
    pub(super) fn server_exiting(&self) -> bool {
        self.server
            .conn()
            .is_some_and(crate::Connection::server_exiting)
    }

    /// Takes the link worker's replies until it has answered every launch handed to it, or `bound` passes (logged).
    fn await_launches(&mut self, bound: Duration) {
        let deadline = Instant::now() + bound;
        while self.windows.in_flight > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.link_worker.recv_timeout(left) {
                Some(Reply::Launched { shows, result }) => {
                    let _ = self.launch_answered(&shows, result);
                }
                Some(_) => {}
                None => {
                    tracing::warn!(
                        unanswered = self.windows.in_flight,
                        "the window exits before the link worker ran its launches; they may not open"
                    );
                    return;
                }
            }
        }
    }

    /// Forgets offers, launches and the tab bar's wheel pick from a server
    /// that is gone (its ids mean nothing to the next one). The `Sync` ids
    /// go on rising (see [`WindowsUi::next_sync`]).
    pub(super) fn reset_windows(&mut self) {
        self.windows.launches = LaunchQueue::default();
        self.windows.drops = DropOffers::default();
        self.windows.tab_bar_cache.forget_pick();
    }
}

mod launch;
#[cfg(test)]
mod tests;
