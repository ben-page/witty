//! The questions agents ask the user about their messages: each earns one notification.
//!
//! While its question is open an agent also says itself that it waits for the user, in its status or in a notification
//! of its own, some seconds in and again as it ends. All of that is the one event.

use std::collections::HashMap;
use std::time::Instant;

use witty_protocol::{OverviewTerminal, StatusView, TerminalId};

use super::PROGRAM_WINDOW;

#[derive(Clone, Copy, Debug)]
enum State {
    Open,
    /// A view came without it then. What the program says about it can still follow, for [`PROGRAM_WINDOW`].
    Ended(Instant),
    /// It ended where the user was looking, so they know: what the program says from now on is something else.
    Over,
}

#[derive(Debug)]
struct Question {
    /// The server's number for it. The numbers start again with the server, and so does the tray's policy: it ends with
    /// its connection.
    id: u64,
    /// The user was notified of it, or by the program itself.
    noticed: bool,
    state: State,
}

/// The last question of each terminal. It is kept after its end: an agent that is stopped and continued comes back with
/// the same one.
#[derive(Debug, Default)]
pub(super) struct Questions(HashMap<TerminalId, Question>);

impl Questions {
    /// Takes the question that `t` has in a view; whether that is a new one. One that is open in the `first` view is
    /// none, and counts as notified: the tray that was there before did it. With `answered_here`, a question that is gone
    /// from this view ended before the user's eyes.
    pub(super) fn see(
        &mut self,
        t: &OverviewTerminal,
        first: bool,
        answered_here: bool,
        now: Instant,
    ) -> bool {
        let term = t.view.id;
        let last = self.0.get_mut(&term);
        let Some(id) = t.view.question() else {
            if let Some(q) = last.filter(|q| matches!(q.state, State::Open)) {
                q.state = if answered_here {
                    State::Over
                } else {
                    State::Ended(now)
                };
            }
            return false;
        };
        if let Some(q) = last.filter(|q| q.id == id) {
            q.state = State::Open;
            return false;
        }
        let question = Question {
            id,
            noticed: first,
            state: State::Open,
        };
        self.0.insert(term, question);
        !first
    }

    /// The user was notified of something in `term`: if it asks, that was it.
    pub(super) fn noticed(&mut self, term: TerminalId) {
        if let Some(q) = self.0.get_mut(&term) {
            q.noticed = true;
        }
    }

    /// Whether what the program of `term` says now is about a question the user was notified of.
    pub(super) fn covers_program(&self, term: TerminalId, now: Instant) -> bool {
        self.0.get(&term).is_some_and(|q| {
            q.noticed
                && match q.state {
                    State::Open => true,
                    State::Ended(at) => now.saturating_duration_since(at) < PROGRAM_WINDOW,
                    State::Over => false,
                }
        })
    }

    /// Whether the change of `term` to `status` is about such a question: any while it is open (the agent does nothing
    /// but wait), and only a wait for the user just after.
    pub(super) fn covers_status(&self, term: TerminalId, status: StatusView, now: Instant) -> bool {
        let open = |q: &Question| matches!(q.state, State::Open);
        self.covers_program(term, now)
            && (status == StatusView::NeedsYou || self.0.get(&term).is_some_and(open))
    }

    /// Forgets every terminal that is not `present`.
    pub(super) fn retain(&mut self, present: impl Fn(&TerminalId) -> bool) {
        self.0.retain(|t, _| present(t));
    }
}
