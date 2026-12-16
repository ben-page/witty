//! What waits in a session: the queries not yet answered, the ops (scrolls and resizes) not yet done, and the `Sync`s
//! behind them.
//!
//! Each is numbered as the session takes it in, in the order the router handed it over, and those of a kind are done in
//! that order. Between the kinds:
//! - An op runs before every later query, so a query reads what the scrolls and resizes sent before it left.
//! - An op overtakes every earlier query, so a scroll does not wait for a running search.
//! - A `Sync`'s `Synced` is written once every query and op handed over before it is done. It waits for no later one,
//!   and no other message waits for it.
//!
//! A query and an op stay first of their kind until they are done with, so a `Sync` taken in while one waits for its
//! terminal's lock waits for it too.
//!
//! Each counts against the window's queue budget from its hand-over (`crate::client::Outbox`) until it leaves here.

use std::collections::VecDeque;
use std::io;

use jetty_core::TerminalId;
use jetty_protocol::ServerMsg;

use super::write_or_drop;
use crate::client::{Latest, SharedStream};
use crate::query::{Answer, Query};
use crate::term_op::TermOp;

/// See the module docs. Every queue is oldest first, each entry with its number.
pub(super) struct Line {
    /// Boxed as it was handed over (`Outgoing::Query`).
    queries: VecDeque<(u64, Box<Query>)>,
    ops: VecDeque<(u64, TermOp)>,
    /// The id to write in each `Synced`.
    syncs: VecDeque<(u64, u64)>,
    /// The number given last.
    last: u64,
}

impl Line {
    pub(super) fn new() -> Self {
        Self {
            queries: VecDeque::new(),
            ops: VecDeque::new(),
            syncs: VecDeque::new(),
            last: 0,
        }
    }

    /// Whether nothing waits: a `Sync` never waits alone.
    pub(super) fn is_empty(&self) -> bool {
        self.queries.is_empty() && self.ops.is_empty()
    }

    fn number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// Takes in query `q`, just handed over. An unanswered query it supersedes
    /// is answered at once and dropped (at most one: each arrival drops the
    /// one before it); the `Sync`s that waited only for it are then written.
    pub(super) fn add_query(
        &mut self,
        q: Box<Query>,
        stream: &mut SharedStream,
        latest: &Latest,
    ) -> io::Result<()> {
        let superseded = self.queries.iter().position(|(_, old)| q.supersedes(old));
        if let Some((_, old)) = superseded.and_then(|i| self.queries.remove(i)) {
            write_answer(&old, old.empty(), stream, latest)?;
            self.write_syncs(stream, latest)?;
        }
        let number = self.number();
        self.queries.push_back((number, q));
        Ok(())
    }

    /// Takes in `op`, just handed over.
    pub(super) fn add_op(&mut self, op: TermOp) {
        let number = self.number();
        self.ops.push_back((number, op));
    }

    /// Takes in a `Sync { id }`, just handed over: its `Synced` is written now
    /// if nothing waits, else once what waits is done.
    pub(super) fn add_sync(
        &mut self,
        id: u64,
        stream: &mut SharedStream,
        latest: &Latest,
    ) -> io::Result<()> {
        let number = self.number();
        self.syncs.push_back((number, id));
        self.write_syncs(stream, latest)
    }

    /// The number of the first query: while it waits for its terminal's lock,
    /// another number (or none) says that it was superseded.
    pub(super) fn first_query(&self) -> Option<u64> {
        self.queries.front().map(|(number, _)| *number)
    }

    /// The query to step next, with its number; `None` while an op handed over
    /// before it waits.
    pub(super) fn next_query(&mut self) -> Option<(u64, &mut Query)> {
        let op = self.ops.front().map(|(number, _)| *number);
        let (number, q) = self.queries.front_mut()?;
        if op.is_some_and(|op| op < *number) {
            return None;
        }
        Some((*number, q))
    }

    /// Answers the first query with `answer` (`None`: empty) and drops it, then
    /// writes the `Sync`s that waited only for it.
    pub(super) fn query_done(
        &mut self,
        answer: Option<Answer>,
        stream: &mut SharedStream,
        latest: &Latest,
    ) -> io::Result<()> {
        if let Some((_, q)) = self.queries.pop_front() {
            let answer = answer.unwrap_or_else(|| q.empty());
            write_answer(&q, answer, stream, latest)?;
        }
        self.write_syncs(stream, latest)
    }

    /// How many ops wait.
    pub(super) fn ops(&self) -> usize {
        self.ops.len()
    }

    /// The op to run next.
    pub(super) fn next_op(&self) -> Option<&TermOp> {
        self.ops.front().map(|(_, op)| op)
    }

    /// Drops the first op, run or skipped, then writes the `Sync`s that waited
    /// only for it.
    pub(super) fn op_done(&mut self, stream: &mut SharedStream, latest: &Latest) -> io::Result<()> {
        if self.ops.pop_front().is_some() {
            latest.uncount_op();
        }
        self.write_syncs(stream, latest)
    }

    /// Terminal `t` exited. Each of its queries is answered empty in its turn,
    /// as a refused one, and each of its ops is skipped in its turn.
    pub(super) fn forget(&mut self, t: TerminalId) {
        for (_, q) in self.queries.iter_mut().filter(|(_, q)| q.term() == t) {
            q.drop_state();
        }
        for (_, op) in self.ops.iter_mut().filter(|(_, op)| op.term() == t) {
            op.drop_handle();
        }
    }

    /// Empties the line for a window that is closing, taking no terminal's
    /// lock: the ops are dropped, then each query is answered empty and each
    /// `Sync` gets its `Synced`, in the order they were handed over. Stops at
    /// the first write that fails; what is left then stays counted against the
    /// window's queue budget, which goes away with the connection, so the
    /// count can affect nothing.
    pub(super) fn close(&mut self, stream: &mut SharedStream, latest: &Latest) -> io::Result<()> {
        if !self.ops.is_empty() {
            tracing::debug!(
                ops = self.ops.len(),
                "dropped the scrolls and resizes still waiting at the close"
            );
        }
        for _ in self.ops.drain(..) {
            latest.uncount_op();
        }
        self.write_syncs(stream, latest)?;
        while !self.queries.is_empty() {
            self.query_done(None, stream, latest)?;
        }
        Ok(())
    }

    /// Writes the `Synced` of every `Sync` with no query and no op ahead of it.
    fn write_syncs(&mut self, stream: &mut SharedStream, latest: &Latest) -> io::Result<()> {
        let query = self.queries.front().map(|(number, _)| *number);
        let op = self.ops.front().map(|(number, _)| *number);
        let done = |sync: u64| [query, op].iter().flatten().all(|first| sync < *first);
        while let Some((_, id)) = self.syncs.pop_front_if(|(number, _)| done(*number)) {
            let synced = ServerMsg::Synced { id };
            latest.uncount(&synced);
            write_or_drop(stream, &synced)?;
        }
        Ok(())
    }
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
