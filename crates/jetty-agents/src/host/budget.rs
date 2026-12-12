//! How long one terminal's monitor may hold the host thread (#282). All terminals share that
//! thread and a step cannot be interrupted, so both limits are read after a step returns: a slice
//! per drive, after which the terminal's remaining inputs wait behind the other terminals' work,
//! and a hard limit per step, over which the terminal's monitor ends.
//!
//! A step is one input handed to a monitor plus the acting on its outputs (the file reads and
//! first watch polls they trigger), or the acting on a new monitor's first outputs.

use std::time::{Duration, Instant};

/// A drive's slice and a step's hard limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Budget {
    /// How long one drive runs before the terminal's remaining inputs go behind the other
    /// terminals' work.
    pub(super) slice: Duration,
    /// The most one step may take before its terminal's monitor ends.
    pub(super) hard_limit: Duration,
}

/// What a step left of the budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Spent {
    /// The drive goes on.
    Within,
    /// The drive used its slice: what is left of it waits for the other terminals.
    SliceUsed,
    /// The step took this long, over the hard limit: the terminal's monitor ends.
    OverLimit(Duration),
}

impl Budget {
    /// The verdict on a step of a drive that began at `drive_start`, the step beginning at
    /// `step_start` and returning at `now`. A clock that went backwards counts as no time.
    pub(super) fn after_step(
        &self,
        drive_start: Instant,
        step_start: Instant,
        now: Instant,
    ) -> Spent {
        let step = now.saturating_duration_since(step_start);
        if step > self.hard_limit {
            Spent::OverLimit(step)
        } else if now.saturating_duration_since(drive_start) >= self.slice {
            Spent::SliceUsed
        } else {
            Spent::Within
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);
    const BUDGET: Budget = Budget {
        slice: Duration::from_millis(250),
        hard_limit: Duration::from_secs(1),
    };

    #[test]
    fn a_step_within_both_limits_goes_on() {
        let t0 = Instant::now();
        assert_eq!(BUDGET.after_step(t0, t0, t0), Spent::Within);
        assert_eq!(
            BUDGET.after_step(t0, t0 + 100 * MS, t0 + 249 * MS),
            Spent::Within
        );
    }

    #[test]
    fn a_drive_at_its_slice_has_used_it() {
        let t0 = Instant::now();
        assert_eq!(
            BUDGET.after_step(t0, t0 + 200 * MS, t0 + 250 * MS),
            Spent::SliceUsed
        );
        // One step alone can use the slice.
        assert_eq!(BUDGET.after_step(t0, t0, t0 + 900 * MS), Spent::SliceUsed);
    }

    #[test]
    fn a_step_over_the_hard_limit_is_over_it_whatever_the_slice() {
        let t0 = Instant::now();
        let over = 1001 * MS;
        assert_eq!(BUDGET.after_step(t0, t0, t0 + over), Spent::OverLimit(over));
        // At the limit is still within it.
        assert_eq!(BUDGET.after_step(t0, t0, t0 + 1000 * MS), Spent::SliceUsed);
    }

    #[test]
    fn a_clock_that_went_backwards_counts_as_no_time() {
        let t0 = Instant::now() + Duration::from_secs(10);
        let earlier = Instant::now();
        assert_eq!(BUDGET.after_step(t0, t0, earlier), Spent::Within);
    }
}
