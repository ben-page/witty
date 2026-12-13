//! Workspace views caused by terminal output, paced per window by [`ViewPace`](super::view_pace::ViewPace), and
//! the Overview, paced the same way by its own (`overview`).
//!
//! A terminal's events (titles, folders, program status, shell marks, bells, notifications), and the context answers
//! its folder changes ask for, offer their window a view: the first after a quiet interval goes at once, the rest mark
//! the window pending, and the turn's flush sends its one view with the latest state when the interval ends. While a
//! window is pending, an event only changes the model: it reads no folder and builds no view. Everything else (a
//! client's message, an agent hook, a status timer, the poll) sends at once, and a view sent at once to a pending
//! window is its paced view, sent early. The same events, and the views they send, mark the Overview stale from output,
//! so it too is published once per interval; the needs-you count is not paced. A `Sync` flushes every pending window
//! and the pending Overview before its answer; a window that leaves is forgotten.

use jetty_core::{WindowId, WorkspaceId};

use super::Router;
use super::view_pace::Offer;

/// What caused a change a window's view may show, which decides whether that view is paced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ViewCause {
    /// A terminal's output: the view is paced.
    Output,
    /// Anything else: the view goes at once.
    Immediate,
}

impl Router {
    /// Offers the window showing `ws` a view caused by terminal output: sent now if its interval has ended, else
    /// left for the flush ([`flush_views`](Self::flush_views)).
    pub(super) fn refresh_from_output(&mut self, ws: WorkspaceId) {
        let Some(w) = self.model.workspace(ws).and_then(|wk| wk.shown_in) else {
            return;
        };
        if self.view_pace.offer(w, self.now.at) == Offer::SendNow {
            self.refresh_by(ws, ViewCause::Output);
        }
    }

    /// The turn's flush: each window whose pending view's interval ended is sent the view of the workspace it shows
    /// now.
    pub(super) fn flush_views(&mut self) {
        let mut due = Vec::new();
        self.view_pace.due(self.now.at, &mut due);
        for w in due {
            if let Some(ws) = self.connections.workspace_of(w) {
                self.refresh_by(ws, ViewCause::Output);
            }
        }
    }

    /// Sends every pending window its view now, whatever is left of its interval (a `Sync` asked for the state).
    pub(super) fn flush_all_views(&mut self) {
        let mut pending = Vec::new();
        self.view_pace.take_all(&mut pending);
        for w in pending {
            if let Some(ws) = self.connections.workspace_of(w) {
                self.refresh_by(ws, ViewCause::Output);
                self.view_pace.sent(w, self.now.at);
            }
        }
    }

    /// Window `w` was just sent its view: a view waiting for `w`'s interval went with it, so the interval starts
    /// now and nothing is left for the flush. A window with none waiting keeps its interval: a view caused by
    /// anything but output does not delay the next output's view.
    pub(super) fn view_sent(&mut self, w: WindowId) {
        if self.view_pace.is_pending(w) {
            self.view_pace.sent(w, self.now.at);
        }
    }
}

#[cfg(test)]
mod tests;
