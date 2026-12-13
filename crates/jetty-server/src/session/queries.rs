//! The session's queries (`crate::query`): kept in the order the router handed
//! them over and answered in that order, with at most one step between two
//! looks at the session's other inputs (every message ready at a look is
//! handled first), so other messages for the window overtake a running query.
//! A newer search supersedes one of the same terminal not yet answered, and a
//! visible-match search one of its own kind: the older is answered at once,
//! empty (`Gone` for a search), and dropped.
//!
//! When the window is closed (`Outgoing::Close`), every query still waiting
//! is answered at once, empty if it had not finished (no step, no terminal
//! lock), and each `Sync` in the line gets its `Synced`, in their order in the
//! line, before the last message (`WindowClosed` or `HandedOff`). What the
//! router hands over after the close gets no answer: the last message ends the
//! connection. A connection cut without a last message answers nothing.
//!
//! A query counts against the window's queue budget from its hand-over
//! (`Outbox::query`) until its answer is written here.
//!
//! A `Sync` waits in the same line: its `Synced` is written once every query
//! handed over before it is answered (at once when none waits), so it follows
//! their answers as it follows every message queued before it. It counts
//! against the budget like a query (`Outbox::sync`) until its `Synced` is
//! written. A superseded query leaves the line early, answered; a `Sync`
//! never moves.
//!
//! A panic in a query's step is contained (standards §2): the query is
//! answered empty, the session never reads the terminal again, and the router
//! is told once, so it stops the terminal.

use std::any::Any;
use std::collections::VecDeque;
use std::io;
use std::panic::{self, AssertUnwindSafe};

use jetty_core::TerminalId;
use jetty_protocol::ServerMsg;
use jetty_term::TermState;

use super::{Session, lock_responsive, write_or_drop};
use crate::client::{Latest, SharedStream};
use crate::query::{Answer, Query};

/// The queries waiting for their answer, and the `Sync`s behind them, oldest
/// first. Each has an id for its time here, so a step that waited for a lock
/// can tell whether its query is still the next. A `Sync` is never first:
/// it is written as soon as nothing is ahead of it.
pub(super) struct Queries {
    waiting: VecDeque<(u64, Waiting)>,
    last_id: u64,
}

/// What waits in [`Queries`].
enum Waiting {
    /// Boxed as it was handed over (`Outgoing::Query`).
    Query(Box<Query>),
    /// A `Sync`'s id, to write in its `Synced`.
    Sync(u64),
}

impl Queries {
    pub(super) fn new() -> Self {
        Self {
            waiting: VecDeque::new(),
            last_id: 0,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Lets go of the state of every waiting query on terminal `t`: each is
    /// answered empty in its turn, as a refused one.
    pub(super) fn drop_states_of(&mut self, t: TerminalId) {
        for (_, w) in &mut self.waiting {
            if let Waiting::Query(q) = w
                && q.term() == t
            {
                q.drop_state();
            }
        }
    }

    /// The id of the query answered next.
    pub(super) fn next_id(&self) -> Option<u64> {
        self.waiting.front().map(|(id, _)| *id)
    }

    /// Takes in query `q`, just handed over. An unanswered query it supersedes
    /// is answered at once and dropped (at most one: each arrival drops the
    /// one before it); the `Sync`s it was the last query ahead of are then
    /// written.
    pub(super) fn arrive(
        &mut self,
        q: Box<Query>,
        stream: &mut SharedStream,
        latest: &Latest,
    ) -> io::Result<()> {
        let superseded = self.waiting.iter().position(|(_, old)| match old {
            Waiting::Query(old) => q.supersedes(old),
            Waiting::Sync(_) => false,
        });
        if let Some(i) = superseded
            && let Some((_, Waiting::Query(old))) = self.waiting.remove(i)
        {
            write_answer(&old, old.empty(), stream, latest)?;
            self.write_syncs(stream, latest)?;
        }
        self.push(Waiting::Query(q));
        Ok(())
    }

    /// Takes in a `Sync { id }`, just handed over: its `Synced` is written now
    /// if no query waits, else once those waiting are answered.
    pub(super) fn sync(
        &mut self,
        id: u64,
        stream: &mut SharedStream,
        latest: &Latest,
    ) -> io::Result<()> {
        self.push(Waiting::Sync(id));
        self.write_syncs(stream, latest)
    }

    fn push(&mut self, w: Waiting) {
        self.last_id += 1;
        self.waiting.push_back((self.last_id, w));
    }

    /// Empties the line, oldest first, for a window that is closing: each
    /// query is answered empty, without a step, and each `Sync` gets its
    /// `Synced`. Stops at the first write that fails; the entries left in
    /// the line then stay counted against the window's queue budget, which
    /// goes away with the connection, so the count can affect nothing.
    pub(super) fn answer_all_empty(
        &mut self,
        stream: &mut SharedStream,
        latest: &Latest,
    ) -> io::Result<()> {
        while !self.waiting.is_empty() {
            self.answer_next(None, stream, latest)?;
        }
        Ok(())
    }

    /// Answers the next query with `answer` (`None`: empty) and drops it, then
    /// writes the `Sync`s that waited only for it.
    fn answer_next(
        &mut self,
        answer: Option<Answer>,
        stream: &mut SharedStream,
        latest: &Latest,
    ) -> io::Result<()> {
        match self.waiting.pop_front() {
            Some((_, Waiting::Query(q))) => {
                let answer = answer.unwrap_or_else(|| q.empty());
                write_answer(&q, answer, stream, latest)?;
            }
            Some((_, Waiting::Sync(id))) => write_synced(id, stream, latest)?,
            None => return Ok(()),
        }
        self.write_syncs(stream, latest)
    }

    /// Writes the `Synced` of every `Sync` with no query ahead of it.
    fn write_syncs(&mut self, stream: &mut SharedStream, latest: &Latest) -> io::Result<()> {
        while let Some((_, Waiting::Sync(id))) = self.waiting.front() {
            let id = *id;
            self.waiting.pop_front();
            write_synced(id, stream, latest)?;
        }
        Ok(())
    }
}

/// Writes `Synced { id }` and stops counting its `Sync` against the window's
/// budget.
fn write_synced(id: u64, stream: &mut SharedStream, latest: &Latest) -> io::Result<()> {
    let synced = ServerMsg::Synced { id };
    latest.uncount(&synced);
    write_or_drop(stream, &synced)
}

/// Writes `answer` to `q` and stops counting `q` against the window's budget.
fn write_answer(
    q: &Query,
    answer: Answer,
    stream: &mut SharedStream,
    latest: &Latest,
) -> io::Result<()> {
    let (reply, notice) = q.reply(answer);
    let written = write_or_drop(stream, &reply)
        .and_then(|()| notice.map_or(Ok(()), |n| write_or_drop(stream, &n)));
    latest.uncount_query(q);
    written
}

impl Session {
    /// Spends at most one step, `step`, on the next query (`Query::step`; a
    /// test may pass another, so a panic in it can be tested).
    /// The terminal's lock is awaited as for a push, writing the
    /// router's messages meanwhile; a query superseded while it waits is not
    /// stepped.
    pub(super) fn query_step_with(
        &mut self,
        step: &mut impl FnMut(&mut Query, &TermState) -> Option<Answer>,
    ) -> io::Result<()> {
        let Some((id, waiting)) = self.queries.waiting.front_mut() else {
            return Ok(());
        };
        let q = match waiting {
            Waiting::Query(q) => q,
            // Not reached: a `Sync` is written as soon as it is first. Written all the same.
            Waiting::Sync(_) => return self.answer_next(None),
        };
        let (id, term) = (*id, q.term());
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
            &mut self.queries,
            Some(id),
        )?
        else {
            // Superseded while it waited, and answered then.
            return Ok(());
        };
        let Some((_, Waiting::Query(q))) = self.queries.waiting.front_mut() else {
            return Ok(());
        };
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
        self.queries
            .answer_next(answer, &mut self.stream, &self.out.latest)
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
