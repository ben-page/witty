//! Where a walking call stands.

use std::time::Instant;

use crossbeam_channel::Receiver;

use super::{ProbeError, ProbeGuard};

/// Given to the call of [`Prober::run_walk`](super::Prober::run_walk), which names through it each path it is about to
/// touch, so that a timeout knows what the call hangs on (see the `probe` module).
pub struct Walk {
    /// The guard that keeps where the call stands.
    guard: ProbeGuard,
    /// The end signal of the worker that runs the call. A worker runs one call at a time, so it names this one.
    call: Receiver<Instant>,
}

impl Walk {
    /// The walk of the call on the worker that signals on `call`.
    pub(super) fn new(guard: ProbeGuard, call: Receiver<Instant>) -> Self {
        Self { guard, call }
    }

    /// Says that the call is about to touch `canonical`: absolute, with every symlink before its last name resolved, so
    /// its string names the mount the touch runs in. Call it before each touch of a new path, and touch that path only
    /// on `Ok`. It never blocks on the filesystem.
    ///
    /// The path becomes the one this call stands at, also when the call has outlived its timeout: its refusals then
    /// move here from the path before.
    ///
    /// # Errors
    ///
    /// The refusals of [`Prober::run`](super::Prober::run), but for a full guard: this call has its thread already.
    /// [`Blocked`](ProbeError::Blocked) or [`MountBlocked`](ProbeError::MountBlocked) when another call is stuck on
    /// `canonical`, above it or on its mount (this call never refuses itself), and [`Cooling`](ProbeError::Cooling).
    /// The call then still stands where it did: it must touch nothing more and return.
    pub fn step(&self, canonical: &str) -> Result<(), ProbeError> {
        self.guard.step(&self.call, canonical)
    }
}
