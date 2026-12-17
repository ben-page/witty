//! When the X11 key tap needs its helper thread, and for which job: a pure schedule on the `now` it is given. At most
//! one job runs at a time; a failed one is tried again on the raise's backoff ([`Retry`]), unless the server or the
//! window refused for good.

use std::time::Instant;

use crate::x11::retry::Retry;

/// A helper thread's job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Job {
    /// Connect, select the events, and read the keymap and the modifiers: the tap's connection.
    Connect,
    /// Read the keymap again, on a short connection of its own.
    Read,
}

/// The tap's schedule: whether it is connected, the job running, and whether the keymap changed since the last read
/// began.
#[derive(Debug, Default)]
pub(super) struct Plan {
    connected: bool,
    running: Option<Job>,
    /// A keymap change came that no read since covers: one read is due, however many changes came.
    stale: bool,
    retry: Retry,
    /// A job was refused for good: no job runs again.
    refused: bool,
}

impl Plan {
    /// The job to start at `now`, marked running: none while one runs or the backoff is not due; else the connect
    /// while there is no connection, a read while the keymap is stale, or nothing.
    pub(super) fn next(&mut self, now: Instant) -> Option<Job> {
        if self.refused || self.running.is_some() || !self.retry.due(now) {
            return None;
        }
        let job = if !self.connected {
            Job::Connect
        } else if self.stale {
            self.stale = false;
            Job::Read
        } else {
            return None;
        };
        self.running = Some(job);
        Some(job)
    }

    /// The keymap changed: one read is due after the one running, if any.
    pub(super) fn changed(&mut self) {
        if self.connected {
            self.stale = true;
        }
    }

    /// The running job ended at `now`, `ok` or not. Returns whether its result is to be used: not a read that ends
    /// after the connection was lost (the next connect reads the keymap itself). A failure schedules the next try
    /// on the backoff; a failed read leaves the keymap stale, so that try reads again.
    pub(super) fn ended(&mut self, ok: bool, now: Instant) -> bool {
        let Some(job) = self.running.take() else {
            return false;
        };
        if job == Job::Read && !self.connected {
            return false;
        }
        if ok {
            self.retry.succeeded();
            self.connected = true;
        } else {
            self.retry.failed(now);
            if job == Job::Read {
                self.stale = true;
            }
        }
        true
    }

    /// The job that just ended was refused for good (the server lacks or refuses what the tap needs, or the window is
    /// gone): no job runs again.
    pub(super) fn refuse(&mut self) {
        self.connected = false;
        self.stale = false;
        self.refused = true;
    }

    /// The connection went at `now`: the next connect is due on the backoff.
    pub(super) fn lost(&mut self, now: Instant) {
        self.connected = false;
        self.stale = false;
        self.retry.failed(now);
    }

    /// The job running, if any.
    pub(super) fn running(&self) -> Option<Job> {
        self.running
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::x11::retry::{RETRY_FIRST, just_before};

    #[test]
    fn the_first_job_connects_and_one_runs_at_a_time() {
        let t0 = Instant::now();
        let mut plan = Plan::default();
        assert_eq!(plan.next(t0), Some(Job::Connect));
        assert_eq!(plan.next(t0), None, "one runs");
        assert!(plan.ended(true, t0));
        assert_eq!(plan.next(t0), None, "connected, nothing stale");
    }

    #[test]
    fn a_failed_connect_waits_for_the_backoff() {
        let t0 = Instant::now();
        let mut plan = Plan::default();
        plan.next(t0);
        assert!(plan.ended(false, t0));
        assert_eq!(plan.next(just_before(t0 + RETRY_FIRST)), None);
        assert_eq!(plan.next(t0 + RETRY_FIRST), Some(Job::Connect));
    }

    #[test]
    fn a_failed_read_reads_again_after_the_backoff() {
        let t0 = Instant::now();
        let mut plan = Plan::default();
        plan.next(t0);
        plan.ended(true, t0);
        plan.changed();
        assert_eq!(plan.next(t0), Some(Job::Read));
        assert!(plan.ended(false, t0));
        assert_eq!(plan.next(just_before(t0 + RETRY_FIRST)), None);
        assert_eq!(plan.next(t0 + RETRY_FIRST), Some(Job::Read));
        assert!(plan.ended(true, t0 + RETRY_FIRST));
        assert_eq!(plan.next(t0 + RETRY_FIRST), None);
    }

    #[test]
    fn a_read_that_ends_after_the_connection_went_is_not_used() {
        let t0 = Instant::now();
        let mut plan = Plan::default();
        plan.next(t0);
        plan.ended(true, t0);
        plan.changed();
        assert_eq!(plan.next(t0), Some(Job::Read));
        plan.lost(t0);
        assert_eq!(plan.next(t0 + RETRY_FIRST), None, "the read still runs");
        assert!(!plan.ended(true, t0 + RETRY_FIRST), "not used");
        assert_eq!(plan.next(t0 + RETRY_FIRST), Some(Job::Connect));
    }

    #[test]
    fn a_refused_connect_is_never_tried_again() {
        let t0 = Instant::now();
        let mut plan = Plan::default();
        assert_eq!(plan.next(t0), Some(Job::Connect));
        assert!(plan.ended(false, t0));
        plan.refuse();
        for later in [
            RETRY_FIRST,
            Duration::from_secs(60),
            Duration::from_hours(24),
        ] {
            assert_eq!(plan.next(t0 + later), None, "{later:?} later");
        }
        plan.changed();
        plan.lost(t0);
        assert_eq!(
            plan.next(t0 + Duration::from_hours(24)),
            None,
            "after a change and a loss"
        );
    }

    #[test]
    fn a_refused_read_ends_the_reads_too() {
        let t0 = Instant::now();
        let mut plan = Plan::default();
        plan.next(t0);
        plan.ended(true, t0);
        plan.changed();
        assert_eq!(plan.next(t0), Some(Job::Read));
        assert!(plan.ended(false, t0));
        plan.refuse();
        plan.changed();
        assert_eq!(plan.next(t0 + Duration::from_hours(24)), None);
    }

    #[test]
    fn a_change_without_a_connection_asks_for_nothing() {
        let t0 = Instant::now();
        let mut plan = Plan::default();
        plan.changed();
        assert_eq!(plan.next(t0), Some(Job::Connect));
        plan.ended(true, t0);
        assert_eq!(plan.next(t0 + Duration::from_secs(1)), None);
    }
}
