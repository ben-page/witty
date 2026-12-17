//! How long one terminal's monitor may hold the host thread (#282). All terminals share that
//! thread and a step cannot be interrupted, so the budget is read after a step returns: a slice
//! per drive, after which the terminal's remaining inputs wait behind the other terminals' work.
//! The slice alone bounds how long the other terminals wait for anything but the one step under
//! way; isolating that step too needs a thread per monitored terminal (the worker-thread
//! follow-up). A step over the slow-step threshold is reported, and its monitor runs on: a long
//! but valid transcript line is not cut short.
//!
//! A step is one input handed to a monitor plus the acting on its outputs (the file reads and
//! first watch polls they trigger), or the acting on a new monitor's first outputs.

use std::time::{Duration, Instant};

/// A drive's slice and the step time past which a step is reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Budget {
    /// How long one drive runs before the terminal's remaining inputs go behind the other
    /// terminals' work.
    pub(super) slice: Duration,
    /// A step longer than this is reported (a threshold, not a limit: the step has run).
    pub(super) slow_step: Duration,
}

/// What a step left of the drive's slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Spent {
    /// The drive goes on.
    Within,
    /// The drive used its slice: what is left of it waits for the other terminals.
    SliceUsed,
}

impl Budget {
    /// The verdict on a step of a drive that began at `drive_start`, the step returning at `now`.
    /// A clock that went backwards counts as no time.
    pub(super) fn after_step(&self, drive_start: Instant, now: Instant) -> Spent {
        if now.saturating_duration_since(drive_start) >= self.slice {
            Spent::SliceUsed
        } else {
            Spent::Within
        }
    }

    /// How long a step that began at `step_start` and returned at `now` took, if that is over
    /// the slow-step threshold. A clock that went backwards counts as no time.
    pub(super) fn slow(&self, step_start: Instant, now: Instant) -> Option<Duration> {
        let step = now.saturating_duration_since(step_start);
        (step > self.slow_step).then_some(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);
    const BUDGET: Budget = Budget {
        slice: Duration::from_millis(250),
        slow_step: Duration::from_secs(1),
    };

    #[test]
    fn a_step_within_the_slice_goes_on() {
        let t0 = Instant::now();
        assert_eq!(BUDGET.after_step(t0, t0), Spent::Within);
        assert_eq!(BUDGET.after_step(t0, t0 + 249 * MS), Spent::Within);
    }

    #[test]
    fn a_drive_at_its_slice_has_used_it() {
        let t0 = Instant::now();
        assert_eq!(BUDGET.after_step(t0, t0 + 250 * MS), Spent::SliceUsed);
        // However long, a step only uses the slice.
        assert_eq!(BUDGET.after_step(t0, t0 + 5000 * MS), Spent::SliceUsed);
    }

    #[test]
    fn a_step_over_the_threshold_is_slow() {
        let t0 = Instant::now();
        assert_eq!(BUDGET.slow(t0, t0 + 1001 * MS), Some(1001 * MS));
        // At the threshold is not over it; the step is timed from its own start.
        assert_eq!(BUDGET.slow(t0, t0 + 1000 * MS), None);
        assert_eq!(BUDGET.slow(t0 + 500 * MS, t0 + 1400 * MS), None);
    }

    #[test]
    fn a_clock_that_went_backwards_counts_as_no_time() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let earlier = Instant::now();
        assert_eq!(BUDGET.after_step(t0, earlier), Spent::Within);
        assert_eq!(BUDGET.slow(t0, earlier), None);
    }
}
