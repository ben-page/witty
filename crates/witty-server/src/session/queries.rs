//! The session's queries (`crate::query`): answered in the order the router handed
//! them over, with at most one step between two looks at the session's other
//! inputs (every message ready at a look is handled first), so other messages
//! for the window, and its ops, overtake a running query.
//! A span, search, visible-match or Quick Select request replaces an unanswered one of the
//! same kind on that terminal. The session answers the older request at once
//! with `None`, `Gone` or no matches. Where they wait, with the ops and
//! the `Sync`s between them, is the session's `line`.
//!
//! When the window is closed (`Outgoing::Close`), every query still waiting
//! is answered at once, empty if it had not finished (no step, no terminal
//! lock), and each `Sync` in the line gets its `Synced`, in their order in the
//! line, before the last message (`WindowClosed` or `HandedOff`). What the
//! router hands over after the close gets no answer: the last message ends the
//! connection. A connection cut without a last message answers nothing.
//!
//! A panic in a query's step is contained (standards §2): the query is
//! answered empty, the session never reads the terminal again, and the router
//! is told once, so it stops the terminal.

use std::any::Any;
use std::io;
use std::panic::{self, AssertUnwindSafe};

use witty_core::TerminalId;
use witty_term::TermState;

use super::{Session, lock_responsive};
use crate::query::{Answer, Query};

impl Session {
    /// Spends at most one step, `step`, on the next query (`Query::step`; a
    /// test may pass another, so a panic in it can be tested). Nothing while
    /// an op handed over before the query waits: it runs first, in a later
    /// pass.
    /// The terminal's lock is awaited as for a push, writing the router's
    /// messages meanwhile; a query superseded while it waits is not stepped,
    /// and one whose terminal exits meanwhile is answered empty.
    pub(super) fn query_step_with(
        &mut self,
        step: &mut impl FnMut(&mut Query, &TermState) -> Option<Answer>,
    ) -> io::Result<()> {
        let Some((number, q)) = self.line.next_query() else {
            return Ok(());
        };
        let term = q.term();
        let Some(state) = q
            .state()
            .filter(|_| !self.panicked.contains(&term))
            .cloned()
        else {
            // Refused by the router, or a terminal this session no longer reads.
            return self.answer_next(None);
        };
        // Contained as the step below is: a panic leaves only this query half
        // changed, and it is answered empty and dropped.
        match panic::catch_unwind(AssertUnwindSafe(|| q.prepare())) {
            Ok(None) => {}
            Ok(Some(answer)) => return self.answer_next(Some(answer)),
            Err(p) => return self.query_panicked(term, &*p),
        }
        let Some(guard) = lock_responsive(
            &state,
            &mut self.stream,
            &self.out,
            &mut self.deferred,
            &mut self.line,
            Some(number),
        )?
        else {
            // Superseded while it waited, and answered then.
            return Ok(());
        };
        let Some((_, q)) = self.line.next_query() else {
            return Ok(());
        };
        if q.state().is_none() {
            // Its terminal exited while it waited.
            drop(guard);
            return self.answer_next(None);
        }
        // Contained so one terminal's bug does not end this window's session.
        // What a panic leaves is safe to touch: the terminal's lock is a
        // `parking_lot` mutex, which unlocks on unwind and does not poison; a
        // step only reads the terminal (`&TermState`); the query, half done,
        // is answered empty and dropped; and this session never reads the
        // terminal again.
        let stepped = panic::catch_unwind(AssertUnwindSafe(|| step(q, &guard)));
        drop(guard);
        match stepped {
            Ok(None) => Ok(()),
            Ok(Some(answer)) => self.answer_next(Some(answer)),
            Err(p) => self.query_panicked(term, &*p),
        }
    }

    fn answer_next(&mut self, answer: Option<Answer>) -> io::Result<()> {
        self.line
            .query_done(answer, &mut self.stream, &self.out.latest)
    }

    /// After the next query's step on terminal `t` panicked: stops reading
    /// `t` (the router is told) and answers the query empty.
    fn query_panicked(&mut self, t: TerminalId, panic: &(dyn Any + Send)) -> io::Result<()> {
        self.stop_reading(t, "query", panic);
        self.answer_next(None)
    }
}

#[cfg(test)]
mod tests;
