//! The prober's hooks for tests (feature `testing`): stalling a call, moving the clock, counting stuck workers.

use std::time::Duration;

use crossbeam_channel::{Sender, bounded};

use super::Prober;

impl Prober {
    /// Stalls every later call at or under `prefix`, on the worker before it
    /// runs, until the returned sender is dropped.
    pub fn stall_under(&mut self, prefix: &str) -> Sender<()> {
        let (tx, rx) = bounded(0);
        self.gates.push((prefix.to_owned(), rx));
        tx
    }

    /// Waits up to `within` for the guard's stuck workers to end, drops the
    /// ended ones, and is true when none are left.
    pub fn settle(&mut self, within: Duration) -> bool {
        self.guard.settle(within)
    }

    /// Waits up to `within` for the guard's stuck workers to end, without
    /// noticing them as [`run`](Self::run) does, so a test can move the clock
    /// between a stuck call's return and the prober's next call.
    pub fn await_returns(&mut self, within: Duration) {
        self.guard.await_returns(within);
    }

    /// Changes the timeout (not clamped), so a test can stall fast and then
    /// give a healthy probe room.
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    /// Moves the guard's clock forward by `by`, so a test can pass a
    /// cool-down without waiting.
    pub fn advance_clock(&mut self, by: Duration) {
        self.guard.advance_clock(by);
    }

    /// How many paths the guard keeps cooling.
    #[must_use]
    pub fn cooling(&self) -> usize {
        self.guard.cooling()
    }

    /// How many of the guard's workers are stuck.
    #[must_use]
    pub fn stuck(&self) -> usize {
        self.guard.stuck()
    }
}
