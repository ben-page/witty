//! Windows and moving tabs between them: opening a window the server asks
//! for (as a new client process, with an activation token so it gets
//! focus), reporting a tab dragged out and released outside this window,
//! and claiming a tab another window dropped when the pointer has just
//! entered this one (see [`crate::tab_drag`]). Every window this one asks
//! for goes through [`ClientApp::queue_launch`], which in single window mode
//! shows the target here instead.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{DragAndDrop, Rect};
use jetty_config::WindowMode;
use jetty_platform::raw_window_handle::HasDisplayHandle;
use jetty_protocol::{AttachTo, ClientMsg, TabId, TerminalId, WorkspaceId};

use super::command::wire_index;
use super::link_worker::{Job, Reply, WindowOpener};
use super::raise::{RaiseUi, TokenClaim};
use super::{ClientApp, OpenWindow, WindowLaunch, WindowTarget};
use crate::ConnState;
use crate::tab_drag::{DropOffers, Release, classify_release, insert_index};
use crate::tabs::TabDrag;
use crate::token_wait::{Answer, TOKEN_POLL, TokenWait, TokenWaiter};
use crate::workspaces::{WorkspaceOutcome, new_workspace};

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

    /// Where each tab was drawn in the last frame, in index order.
    #[cfg(test)]
    pub(super) fn tab_rects(&self) -> &[Rect] {
        &self.tab_rects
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
        let now = Instant::now();
        self.launches.token_request(now);
        let answer = token.map_or(Answer::NotYet, |t| Answer::from_text(Some(&t)));
        self.launches.poll(answer, now)
    }
}

/// Window launches, oldest first, run one at a time with an activation token
/// each ([`TokenWait`]). The token comes from the window's token source when it
/// has one (see [`launch_step`]), else from eframe. Each holds one request
/// at a time: eframe keeps one token, a second reply overwriting the first;
/// the token source replaces a request in flight, and the replaced request's
/// answer is never delivered. So only the oldest launch asks for one: the
/// next asks once it has run.
#[derive(Default)]
pub(super) struct LaunchQueue {
    /// Oldest first; only the oldest has asked.
    waiting: VecDeque<TokenWait<WindowTarget>>,
}

impl LaunchQueue {
    pub(super) fn push(&mut self, target: WindowTarget) {
        self.waiting.push_back(TokenWait::new(target));
    }

    /// Every queued launch, oldest first, token or not: the window is
    /// closing, so none can wait for one.
    fn drain_all(&mut self) -> Vec<WindowLaunch> {
        self.waiting
            .drain(..)
            .map(|w| WindowLaunch {
                target: w.into_item(),
                activation_token: None,
            })
            .collect()
    }

    fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
}

impl TokenWaiter for LaunchQueue {
    type Out = WindowLaunch;

    /// The next launch to run: the oldest, with the token if one arrived, or without one once
    /// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) has passed since it asked. A token with no
    /// launch waiting is dropped (tokens are single-use and expire). eframe's token that arrives
    /// after its launch went without goes to the next; the token source's is dropped
    /// (`RaiseUi::take_token`).
    fn poll(&mut self, answer: Answer, now: Instant) -> Option<WindowLaunch> {
        if !self.waiting.front()?.due(&answer, now) {
            return None;
        }
        let (target, activation_token) = self.waiting.pop_front()?.go(answer);
        Some(WindowLaunch {
            target,
            activation_token,
        })
    }

    /// Whether to ask for an activation token now: the oldest launch has
    /// not asked yet (marked asked at `now`). Keeps one request in flight.
    fn token_request(&mut self, now: Instant) -> bool {
        self.waiting.front_mut().is_some_and(|w| w.ask(now))
    }
}

/// Whether the launches still queued run when the window exits. Not after
/// Quit and End Everything from this window (`quitting`): the server is
/// ending, and a launch would start a fresh one for a workspace that no longer
/// exists. Not when the server is gone or never answered: its ids mean nothing
/// to the next one. A window the server closed on purpose (`Closed`: its last
/// terminal ended) still opens them: a tab moved out just before is waiting
/// for its window.
fn flush_on_exit(quitting: bool, conn: Option<&ConnState>) -> bool {
    !quitting && matches!(conn, Some(ConnState::Ready | ConnState::Closed))
}

/// How long the window's exit waits for the launches it already handed to the link worker
/// ([`ClientApp::flush_launches`]): the process's exit ends the worker, and a launch it has not run yet would never
/// start. The worker asks the login shell for `$VISUAL` and `$EDITOR` before any job, for up to
/// [`LOGIN_SHELL_TIMEOUT`](jetty_platform::LOGIN_SHELL_TIMEOUT), so a launch sent just after the window started may
/// wait behind it: the bound is that query's plus 2 s for the launch itself. Bound: past it the window exits anyway,
/// and a launch the worker still holds is lost (logged).
pub(super) const LAUNCH_EXIT_WAIT: Duration =
    jetty_platform::LOGIN_SHELL_TIMEOUT.saturating_add(Duration::from_secs(2));

/// Runs every queued launch through `open` on the calling thread (on exit, when no notice can be shown: a failure is
/// logged). Not on the link worker: it is a detached thread, and the process's exit would end it before a launch
/// handed to it ran, leaving a moved-out tab in a detached workspace. No frame follows, so nothing waits on it.
pub(super) fn flush_launches(open: &OpenWindow, queue: &mut LaunchQueue) {
    for l in queue.drain_all() {
        let shows = l.target.clone();
        if let Err(e) = open(l) {
            log_launch_failure(&shows, &e.to_string());
        }
    }
}

/// One frame of launches on a window with a token source, at `now` ([`RaiseUi::token_step`], the step
/// a reveal runs too): the oldest launch takes a token that arrived for it, or goes without once
/// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) has passed since it asked (its claim is then given
/// up); then, if no reveal holds or waits for the window's one request, the oldest launch not yet
/// asking asks the token source. Returns the launch to run.
pub(super) fn launch_step(
    launches: &mut LaunchQueue,
    raise: &mut RaiseUi,
    window: &dyn HasDisplayHandle,
    now: Instant,
) -> Option<WindowLaunch> {
    raise.token_step(TokenClaim::Launch, launches, window, now)
}

/// Logs that the window `shows` did not open, with `e`.
fn log_launch_failure(shows: &WindowTarget, e: &str) {
    tracing::warn!(error = %e, ?shows, "could not open a new window");
}

/// The notice that the window `shows` did not open, with `e`.
pub(super) fn launch_notice(shows: &WindowTarget, e: &str) -> String {
    match shows {
        WindowTarget::Workspace(_) => format!(
            "Could not open a new window: {e}. The tab is in a detached workspace; \
             launching Jetty opens it."
        ),
        WindowTarget::NewWorkspace { .. } | WindowTarget::Overview { .. } => {
            format!("Could not open a new window: {e}.")
        }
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
    /// comes from the window's token source when it has one, sharing its one request with reveals
    /// ([`launch_step`]); else from eframe.
    pub(super) fn launch_windows(&mut self, frame: &mut eframe::Frame) {
        // A relaunch (an upgrade's) holds the token request until it runs.
        if self.relaunch_step(frame) {
            return;
        }
        let now = Instant::now();
        if self.raise.can_make_tokens() {
            if let Some(l) = launch_step(&mut self.windows.launches, &mut self.raise, frame, now) {
                self.open_launch(l);
            }
        } else {
            let mut answer = Answer::from_text(frame.take_activation_token().as_deref());
            while let Some(l) = self
                .windows
                .launches
                .poll(std::mem::replace(&mut answer, Answer::NotYet), now)
            {
                self.open_launch(l);
            }
            if self.windows.launches.token_request(now) {
                frame.request_activation_token();
            }
        }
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

    /// From `logic`: follows the pointer, and claims a tab another window
    /// dropped if the pointer has just entered this window, at the place in
    /// the tab bar under the pointer. The window then asks for focus
    /// (compositors may refuse).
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
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// From `chrome`, after the tab bar (which has taken the drag payload if
    /// the tab was dropped on it, and placed the tab by
    /// [`insert_index`], as [`Self::claim_dropped_tab`] places a tab from
    /// another window): in the frame a dragged tab is released, a release
    /// outside the window offers it to the other windows. `tab_bar` is where
    /// the bar was drawn.
    pub(super) fn tab_bar_drawn(&self, tab_bar: Rect) {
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
            self.send(ClientMsg::DropTabOutside { tab: drag.tab });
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
    /// Deliberate: a quitting window, or one whose server is gone or never answered, neither waits nor opens any
    /// ([`flush_on_exit`]): a quitting window's server is ending, so a launch would only start a fresh one for a
    /// workspace that no longer exists, and a gone server's ids mean nothing to the next one.
    pub(super) fn flush_launches(&mut self, bound: Duration) {
        if !flush_on_exit(self.life.quitting(), self.conn_state().as_ref()) {
            return;
        }
        self.await_launches(bound);
        flush_launches(&self.open_window, &mut self.windows.launches);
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

    /// Forgets offers and launches from a server that is gone (its ids mean
    /// nothing to the next one).
    pub(super) fn reset_windows(&mut self) {
        self.windows.launches = LaunchQueue::default();
        self.windows.drops = DropOffers::default();
    }
}

#[cfg(test)]
mod tests;
