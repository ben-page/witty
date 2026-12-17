//! The guard's hooks for tests (feature `testing`), which [`Prober`](crate::probe::Prober)'s own hooks call.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;

use super::ProbeGuard;

impl ProbeGuard {
    /// Waits up to `within` for the stuck workers to end, drops the ended ones, and is true when none are left.
    pub(crate) fn settle(&self, within: Duration) -> bool {
        self.await_returns(within);
        let mut state = self.lock();
        let now = (state.now)();
        state.reap(now);
        state.stuck.is_empty()
    }

    /// Waits up to `within` for the stuck workers to end, without noticing them as [`admit`](Self::admit) does, so
    /// a test can move the clock between a stuck call's return and the next call. Waits outside the lock.
    pub(crate) fn await_returns(&self, within: Duration) {
        let deadline = Instant::now() + within;
        let waiting: Vec<Receiver<Instant>> = self
            .lock()
            .stuck
            .iter()
            .filter(|s| s.returned.is_none())
            .map(|s| s.ended.clone())
            .collect();
        let mut came = Vec::new();
        for ended in waiting {
            // Gets the return time as the worker ends, or nothing when time is up.
            if let Ok(at) = ended.recv_deadline(deadline) {
                came.push((ended, at));
            }
        }
        let mut state = self.lock();
        for (ended, at) in came {
            if let Some(s) = state
                .stuck
                .iter_mut()
                .find(|s| s.ended.same_channel(&ended))
            {
                s.returned.get_or_insert(at);
            }
        }
    }

    /// Moves the clock forward by `by`, so a test can pass a cool-down without waiting.
    pub(crate) fn advance_clock(&self, by: Duration) {
        let mut state = self.lock();
        let before = Arc::clone(&state.now);
        state.now = Arc::new(move || before() + by);
    }

    /// How many paths are kept cooling.
    pub(crate) fn cooling(&self) -> usize {
        self.lock().cooling.len()
    }

    /// How many workers are stuck.
    pub(crate) fn stuck(&self) -> usize {
        self.lock().stuck.len()
    }
}
