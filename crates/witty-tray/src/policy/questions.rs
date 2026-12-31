//! The questions agents ask the user about their messages: each earns one notification.
//!
//! While its question is open an agent also says itself that it waits for the user, in its status or in a notification
//! of its own, some seconds in and again as it ends. All of that is the one event.

use std::collections::HashMap;
use std::time::Instant;

use witty_protocol::{StatusView, TerminalId};

use super::PROGRAM_WINDOW;

#[derive(Debug)]
struct Question {
    /// The user was notified of it, or by the program itself.
    noticed: bool,
    /// When a view first came without it.
    ended: Option<Instant>,
}

/// Each terminal's question: the open one, or the last for [`PROGRAM_WINDOW`] after its end.
#[derive(Debug, Default)]
pub(super) struct Questions(HashMap<TerminalId, Question>);

impl Questions {
    /// Takes whether `term` asks in a view; whether that is a new question. One that is open in the `first` view is
    /// none, and counts as notified: the tray that was there before did it.
    pub(super) fn see(&mut self, term: TerminalId, asks: bool, first: bool, now: Instant) -> bool {
        let open = self.0.get_mut(&term).filter(|q| q.ended.is_none());
        match (open, asks) {
            (None, true) => {
                let question = Question {
                    noticed: first,
                    ended: None,
                };
                self.0.insert(term, question);
                !first
            }
            (Some(q), false) => {
                q.ended = Some(now);
                false
            }
            (Some(_), true) | (None, false) => false,
        }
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
                && q.ended
                    .is_none_or(|at| now.saturating_duration_since(at) < PROGRAM_WINDOW)
        })
    }

    /// Whether the change of `term` to `status` is about such a question: any while it is open (the agent does nothing
    /// but wait), and only a wait for the user just after.
    pub(super) fn covers_status(&self, term: TerminalId, status: StatusView, now: Instant) -> bool {
        self.covers_program(term, now)
            && (status == StatusView::NeedsYou
                || self.0.get(&term).is_some_and(|q| q.ended.is_none()))
    }

    /// Forgets what is over, and every terminal that is not `present`.
    pub(super) fn retain(&mut self, present: impl Fn(&TerminalId) -> bool, now: Instant) {
        self.0.retain(|t, q| {
            present(t)
                && q.ended
                    .is_none_or(|at| now.saturating_duration_since(at) < PROGRAM_WINDOW)
        });
    }
}
