//! The launch queue and its exit flush: [`LaunchQueue`] holds the windows
//! this one asked for until each has an activation token ([`launch_step`]),
//! and [`flush_launches`] opens what is still queued when the window exits
//! ([`flush_on_exit`] says whether it should; [`LAUNCH_EXIT_WAIT`] bounds the
//! wait for the link worker). A failed launch is logged
//! ([`log_launch_failure`]) or shown ([`launch_notice`]). Opening a window
//! and the glue that drives the queue are in the parent.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use witty_platform::raw_window_handle::HasDisplayHandle;

use super::super::raise::{RaiseUi, TokenClaim};
use super::super::{OpenWindow, WindowLaunch, WindowTarget};
use crate::ConnState;
use crate::token_wait::{Answer, TokenWait, TokenWaiter};

/// Window launches, oldest first, run one at a time with an activation token
/// each ([`TokenWait`]). The token comes from the window's token source (see
/// [`launch_step`]), which replaces a request in flight: the replaced request's
/// answer is never delivered. So only the oldest launch asks for one: the
/// next asks once it has run.
#[derive(Default)]
pub(in crate::app) struct LaunchQueue {
    /// Oldest first; only the oldest has asked.
    waiting: VecDeque<TokenWait<WindowTarget>>,
}

impl LaunchQueue {
    pub(in crate::app) fn push(&mut self, target: WindowTarget) {
        self.waiting.push_back(TokenWait::new(target));
    }

    /// Every queued launch, oldest first, token or not: the window is
    /// closing, so none can wait for one.
    pub(super) fn drain_all(&mut self) -> Vec<WindowLaunch> {
        self.waiting
            .drain(..)
            .map(|w| WindowLaunch {
                target: w.into_item(),
                activation_token: None,
            })
            .collect()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
}

impl TokenWaiter for LaunchQueue {
    type Out = WindowLaunch;

    /// The next launch to run: the oldest, with the token if one arrived, or without one once
    /// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) has passed since it asked. A token with no
    /// launch waiting is dropped (tokens are single-use and expire); so is one that arrives after
    /// its launch went without (`RaiseUi::take_token`).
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

/// Whether the launches still queued run when the window exits. Not when the
/// server is ending (`ending`): Quit and End Everything from this window, or
/// the server said it exits (`ServerMsg::Exiting`: another window's Quit All, a
/// shutdown), and a launch would start a fresh one for a workspace that no
/// longer exists (#85). Not when the server is gone or never answered: its ids
/// mean nothing to the next one. A window the server closed on purpose while it
/// goes on (`Closed` with no `Exiting`: its last terminal ended) still opens
/// them: a tab moved out just before is waiting for its window. A window its
/// user closes while the server exits skips them only if its reader read
/// `Exiting` before the exit; the exit's write flush gives it up to that bound.
pub(super) fn flush_on_exit(ending: bool, conn: Option<&ConnState>) -> bool {
    !ending && matches!(conn, Some(ConnState::Ready | ConnState::Closed))
}

/// How long the window's exit waits for the launches it already handed to the link worker
/// ([`ClientApp::flush_launches`](super::super::ClientApp::flush_launches)): the process's exit ends the worker, and a
/// launch it has not run yet would never start. Launches run on the worker's own launch thread, behind only the
/// launches and relaunches sent before them, never behind the login shell's start-up query or a file check, so the
/// bound need not cover the query's `LOGIN_SHELL_TIMEOUT`. Bound: past it the window exits anyway, and a launch the
/// worker still holds is lost (logged).
pub(in crate::app) const LAUNCH_EXIT_WAIT: Duration = Duration::from_secs(2);

/// Runs every queued launch through `open` on the calling thread (on exit, when no notice can be shown: a failure is
/// logged). Not on the link worker: it is a detached thread, and the process's exit would end it before a launch
/// handed to it ran, leaving a moved-out tab in a detached workspace. No frame follows, so nothing waits on it.
pub(in crate::app) fn flush_launches(open: &OpenWindow, queue: &mut LaunchQueue) {
    for l in queue.drain_all() {
        let shows = l.target.clone();
        if let Err(e) = open(l) {
            log_launch_failure(&shows, &e.to_string());
        }
    }
}

/// One frame of launches at `now` ([`RaiseUi::token_step`], the step
/// a reveal runs too): the oldest launch takes a token that arrived for it, or goes without once
/// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) has passed since it asked (its claim is then given
/// up); then, if no reveal holds or waits for the window's one request, the oldest launch not yet
/// asking asks the token source. Returns the launch to run.
pub(in crate::app) fn launch_step(
    launches: &mut LaunchQueue,
    raise: &mut RaiseUi,
    window: &dyn HasDisplayHandle,
    now: Instant,
) -> Option<WindowLaunch> {
    raise.token_step(TokenClaim::Launch, launches, window, now)
}

/// Logs that the window `shows` did not open, with `e`.
pub(super) fn log_launch_failure(shows: &WindowTarget, e: &str) {
    tracing::warn!(error = %e, ?shows, "could not open a new window");
}

/// The notice that the window `shows` did not open, with `e`.
pub(in crate::app) fn launch_notice(shows: &WindowTarget, e: &str) -> String {
    match shows {
        WindowTarget::Workspace(_) => format!(
            "Could not open a new window: {e}. The tab is in a detached workspace; \
             launching Witty opens it."
        ),
        WindowTarget::NewWorkspace { .. } | WindowTarget::Overview { .. } => {
            format!("Could not open a new window: {e}.")
        }
    }
}
