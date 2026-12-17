//! The X11 session's backoff between tries to connect: a pure schedule on the `now` it is given.

use std::time::{Duration, Instant};

/// The wait after the first failure.
pub(super) const RETRY_FIRST: Duration = Duration::from_secs(1);

/// The longest wait: each failure doubles the wait up to this.
pub(super) const RETRY_MAX: Duration = Duration::from_secs(60);

/// When the next try is due: at once with no failure since the last success; else the wait after the last
/// failure, [`RETRY_FIRST`] doubling with each failure up to [`RETRY_MAX`].
#[derive(Debug, Default)]
pub(super) struct Retry {
    /// Zero with no failure since the last success.
    wait: Duration,
    /// When the next try is due; `None` with no failure.
    next: Option<Instant>,
}

impl Retry {
    /// A try failed at `now`: the next is due after the wait, which doubles (the first: [`RETRY_FIRST`]), up to
    /// [`RETRY_MAX`].
    pub(super) fn failed(&mut self, now: Instant) {
        self.wait = if self.wait.is_zero() {
            RETRY_FIRST
        } else {
            self.wait.saturating_mul(2).min(RETRY_MAX)
        };
        self.next = Some(now + self.wait);
    }

    /// Whether a try is due at `now`.
    pub(super) fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|next| now >= next)
    }

    /// A try succeeded: the next is due at once.
    pub(super) fn succeeded(&mut self) {
        *self = Self::default();
    }

    /// The wait after the last failure; zero with none.
    #[cfg(test)]
    pub(super) fn wait(&self) -> Duration {
        self.wait
    }
}

/// A millisecond before `t`.
#[cfg(test)]
pub(super) fn just_before(t: Instant) -> Instant {
    t.checked_sub(Duration::from_millis(1))
        .expect("an instant past the clock's start")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fails `retry` at `now` and returns the wait it scheduled, checked by [`Retry::due`] on both sides.
    fn fail(retry: &mut Retry, now: Instant) -> Duration {
        retry.failed(now);
        let wait = retry.wait();
        assert!(!retry.due(just_before(now + wait)), "due before its wait");
        assert!(retry.due(now + wait), "not due after its wait");
        wait
    }

    #[test]
    fn the_wait_doubles_to_its_cap_and_a_success_resets_it() {
        let t0 = Instant::now();
        let mut retry = Retry::default();
        assert!(retry.due(t0), "due with no failure");
        retry.failed(t0);
        assert!(!retry.due(just_before(t0 + RETRY_FIRST)));
        assert!(retry.due(t0 + RETRY_FIRST));
        let waits: Vec<_> = (0..8)
            .map(|i| fail(&mut retry, t0 + Duration::from_secs(i * 100)).as_secs())
            .collect();
        assert_eq!(waits, [2, 4, 8, 16, 32, 60, 60, 60]);
        retry.succeeded();
        assert!(retry.due(t0), "due again after a success");
        assert_eq!(
            fail(&mut retry, t0),
            RETRY_FIRST,
            "the wait after a success"
        );
    }
}
