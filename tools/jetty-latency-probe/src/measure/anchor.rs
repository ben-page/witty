//! The probe's samples on `CLOCK_MONOTONIC`: the stamps and the clock pair
//! that converts to them.

use std::fmt;
use std::time::{Duration, Instant};

use crate::probe::TimedSample;

/// One sample's two ends on `CLOCK_MONOTONIC`, in nanoseconds: the clock of
/// the latency trace's stamps ([`jetty_platform::monotonic_ns`]), so the
/// trace's lines for this key fall inside `[injected, seen]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleTimes {
    /// Just before the key was written.
    pub injected: u64,
    /// When the frame that showed the change arrived; `None` for a timeout.
    pub seen: Option<u64>,
}

impl fmt::Display for SampleTimes {
    /// The probe log's line: `injected=<ns> seen=<ns>`, or `seen=none` for a
    /// timeout.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.seen {
            Some(seen) => write!(f, "injected={} seen={seen}", self.injected),
            None => write!(f, "injected={} seen=none", self.injected),
        }
    }
}

/// Converts an [`Instant`] to `CLOCK_MONOTONIC` nanoseconds through one pair
/// of reads of both, taken together.
///
/// On Linux `Instant` reads `CLOCK_MONOTONIC` too, but does not expose its
/// value; the pair supplies the offset. The pair's `Instant` is read between
/// two reads of the nanosecond clock, and its value is their midpoint, so
/// every converted stamp is off by at most half their spread (a few hundred
/// nanoseconds). The offset is the same for every stamp, so differences
/// between converted stamps are exact.
#[derive(Debug, Clone, Copy)]
pub struct MonotonicNs {
    at: Instant,
    ns: u64,
}

impl MonotonicNs {
    /// Takes the pair now.
    #[must_use]
    pub fn now() -> Self {
        let before = jetty_platform::monotonic_ns();
        let at = Instant::now();
        let after = jetty_platform::monotonic_ns();
        Self {
            at,
            ns: before + after.saturating_sub(before) / 2,
        }
    }

    /// `instant` in `CLOCK_MONOTONIC` nanoseconds.
    #[must_use]
    pub fn ns(&self, instant: Instant) -> u64 {
        let nanos = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
        if instant >= self.at {
            self.ns.saturating_add(nanos(instant - self.at))
        } else {
            self.ns.saturating_sub(nanos(self.at - instant))
        }
    }

    /// The sample's two ends in nanoseconds.
    #[must_use]
    pub fn sample(&self, sample: &TimedSample) -> SampleTimes {
        SampleTimes {
            injected: self.ns(sample.injected),
            seen: sample.seen.map(|seen| self.ns(seen)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monotonic_ns_converts_both_sides_of_its_pair() {
        let at = Instant::now();
        let pair = MonotonicNs { at, ns: 1_000_000 };
        assert_eq!(pair.ns(at), 1_000_000);
        assert_eq!(pair.ns(at + Duration::from_micros(5)), 1_005_000);
        let before = at
            .checked_sub(Duration::from_micros(3))
            .expect("an Instant 3 µs before now exists");
        assert_eq!(pair.ns(before), 997_000);

        let near_zero = MonotonicNs { at, ns: 1_000 };
        let earlier = at
            .checked_sub(Duration::from_micros(5))
            .expect("an Instant 5 µs before now exists");
        assert_eq!(near_zero.ns(earlier), 0);
    }
}
