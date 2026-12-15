//! The latency gate's verdict: pure checks over two targets' samples.
//!
//! [`evaluate`] compares baseline A with B under test, one frame
//! (`1000 / refresh_hz` ms) being the allowed difference. It fails, listing
//! every reason, if:
//! - a target has no samples, or more than half of them timed out (its
//!   median is a timeout);
//! - B's median is more than one frame above A's. Medians here rank timeouts
//!   as the slowest samples (+infinity), since a key that never showed is
//!   slower than any that did, so dropping them would bias a median down;
//! - more than [`MAX_TIMEOUT_PERCENT`] of a target's samples timed out;
//! - a target's numbers are implausible ([`check_target`]): its median
//!   (successful samples) is outside (0, 3 frames], or its spread
//!   (p95 − min) is under half a frame, which suggests samples locked to
//!   vsync or a wrong refresh rate;
//! - the capture dropped more than [`MAX_EVICTED_PERCENT`] of a target's
//!   sample count in frames while its keys' changes were awaited: each such
//!   frame can delay a sample by a frame. Frames dropped between keys delay
//!   nothing and are not counted.

use std::fmt;
use std::time::Duration;

use crate::stats::{self, summarize};

/// Most timeouts a target may have, in percent of its samples (spec: 0–5%).
pub const MAX_TIMEOUT_PERCENT: usize = 5;
/// Most frames the capture may drop while a target's keys are awaited, in
/// percent of its sample count.
pub const MAX_EVICTED_PERCENT: u64 = 5;
/// Largest plausible median, in frames.
pub const MAX_PLAUSIBLE_FRAMES: f64 = 3.0;
/// Smallest plausible spread (p95 − min), in frames.
pub const MIN_SPREAD_FRAMES: f64 = 0.5;

/// One target's samples and the frames dropped while they were awaited.
#[derive(Clone, Copy, Debug)]
pub struct Measured<'a> {
    /// One entry per sample: the latency, or `None` for a timeout.
    pub samples: &'a [Option<Duration>],
    /// Frames the capture dropped (its queue was full) between a sample's key
    /// and the end of the wait for its change, over all samples.
    pub evicted: u64,
}

/// Which target of a comparison a check is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The baseline.
    A,
    /// The target under test.
    B,
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::A => "A",
            Self::B => "B",
        })
    }
}

/// One reason the gate failed.
#[derive(Debug, Clone, PartialEq)]
pub enum GateFailure {
    /// The target has no samples at all.
    NoSamples {
        /// The target.
        side: Side,
    },
    /// More than half of the samples timed out, so the median is a timeout.
    MedianTimedOut {
        /// The target.
        side: Side,
        /// Samples that timed out.
        timeouts: usize,
        /// All samples.
        total: usize,
    },
    /// B's median is more than one frame above A's.
    Slower {
        /// `p50(B) − p50(A)`, timeouts ranked slowest, in milliseconds.
        delta_ms: f64,
        /// One frame, in milliseconds.
        frame_ms: f64,
    },
    /// More than [`MAX_TIMEOUT_PERCENT`] of the samples timed out.
    TooManyTimeouts {
        /// The target.
        side: Side,
        /// Samples that timed out.
        timeouts: usize,
        /// All samples.
        total: usize,
    },
    /// The capture dropped more than [`MAX_EVICTED_PERCENT`] of the sample
    /// count in frames.
    FramesDropped {
        /// The target.
        side: Side,
        /// Frames the capture dropped while the samples' changes were awaited.
        evicted: u64,
        /// All samples.
        total: usize,
    },
    /// The median of the successful samples is outside (0, 3 frames].
    Implausible {
        /// The target.
        side: Side,
        /// Its median, in milliseconds.
        p50_ms: f64,
        /// Three frames, in milliseconds.
        max_ms: f64,
    },
    /// The spread (p95 − min) of the successful samples is under half a
    /// frame.
    TooLittleSpread {
        /// The target.
        side: Side,
        /// p95 − min, in milliseconds.
        spread_ms: f64,
        /// Half a frame, in milliseconds.
        min_ms: f64,
    },
}

impl fmt::Display for GateFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::NoSamples { side } => write!(f, "{side}: no samples"),
            Self::MedianTimedOut {
                side,
                timeouts,
                total,
            } => write!(
                f,
                "{side}: the median is a timeout ({timeouts} of {total} samples timed out)"
            ),
            Self::Slower { delta_ms, frame_ms } => write!(
                f,
                "Δp50 {delta_ms:+.1} ms is more than one frame ({frame_ms:.1} ms)"
            ),
            Self::TooManyTimeouts {
                side,
                timeouts,
                total,
            } => write!(
                f,
                "{side}: {timeouts} of {total} samples timed out (more than \
                 {MAX_TIMEOUT_PERCENT}%)"
            ),
            Self::Implausible {
                side,
                p50_ms,
                max_ms,
            } => write!(
                f,
                "{side}: p50 of the successful samples {p50_ms:.1} ms is outside the \
                 plausible (0, {max_ms:.1}] ms (3 frames); is the refresh rate right (--refresh-hz)?"
            ),
            Self::FramesDropped {
                side,
                evicted,
                total,
            } => write!(
                f,
                "{side}: the capture dropped {evicted} frames while sampling {total} keys \
                 (more than {MAX_EVICTED_PERCENT}%); each can delay a sample by a frame"
            ),
            Self::TooLittleSpread {
                side,
                spread_ms,
                min_ms,
            } => write!(
                f,
                "{side}: spread p95 − min {spread_ms:.1} ms is under half a frame \
                 ({min_ms:.1} ms); samples may be locked to vsync, or the refresh rate (--refresh-hz) is wrong"
            ),
        }
    }
}

/// The gate's verdict on a comparison.
#[derive(Debug, Clone, PartialEq)]
pub struct Gate {
    /// A's median, timeouts ranked slowest (+inf if more than half timed
    /// out, NaN with no samples), in milliseconds.
    pub p50_a_ms: f64,
    /// B's median, likewise.
    pub p50_b_ms: f64,
    /// `p50_b_ms − p50_a_ms`.
    pub delta_p50_ms: f64,
    /// One frame, `1000 / refresh_hz`, in milliseconds.
    pub frame_ms: f64,
    /// Every reason the gate failed; empty if it passed.
    pub failures: Vec<GateFailure>,
}

impl Gate {
    /// True if no check failed.
    #[must_use]
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}

/// Judges B against baseline A (see the module docs).
#[must_use]
#[expect(
    clippy::similar_names,
    reason = "`_a_`/`_b_` name the comparison's two sides"
)]
pub fn evaluate(a: Measured<'_>, b: Measured<'_>, refresh_hz: f64) -> Gate {
    let frame_ms = 1000.0 / refresh_hz;
    let (p50_a_ms, p50_b_ms) = (
        stats::median_with_timeouts_ms(a.samples),
        stats::median_with_timeouts_ms(b.samples),
    );
    let delta_p50_ms = p50_b_ms - p50_a_ms;
    let mut failures = check_target(Side::A, a, refresh_hz);
    failures.extend(check_target(Side::B, b, refresh_hz));
    if p50_a_ms.is_finite()
        && p50_b_ms.is_finite()
        && stats::gate_failed(p50_a_ms, p50_b_ms, refresh_hz)
    {
        failures.push(GateFailure::Slower {
            delta_ms: delta_p50_ms,
            frame_ms,
        });
    }
    Gate {
        p50_a_ms,
        p50_b_ms,
        delta_p50_ms,
        frame_ms,
        failures,
    }
}

/// The checks on one target alone: it has samples, its median is not a
/// timeout, at most [`MAX_TIMEOUT_PERCENT`] of its samples timed out, the
/// capture dropped frames numbering at most [`MAX_EVICTED_PERCENT`] of its
/// sample count, and its successful samples are plausible: median in
/// (0, 3 frames], spread (p95 − min) at least half a frame.
#[must_use]
pub fn check_target(side: Side, m: Measured<'_>, refresh_hz: f64) -> Vec<GateFailure> {
    let Measured { samples, evicted } = m;
    let frame_ms = 1000.0 / refresh_hz;
    let summary = summarize(samples);
    let total = samples.len();
    let timeouts = summary.timeouts;
    let mut failures = Vec::new();
    if total == 0 {
        failures.push(GateFailure::NoSamples { side });
        return failures;
    }
    if stats::median_with_timeouts_ms(samples).is_infinite() {
        failures.push(GateFailure::MedianTimedOut {
            side,
            timeouts,
            total,
        });
    }
    if timeouts * 100 > total * MAX_TIMEOUT_PERCENT {
        failures.push(GateFailure::TooManyTimeouts {
            side,
            timeouts,
            total,
        });
    }
    // In `u128`, so that no `evicted` overflows.
    if u128::from(evicted) * 100 > total as u128 * u128::from(MAX_EVICTED_PERCENT) {
        failures.push(GateFailure::FramesDropped {
            side,
            evicted,
            total,
        });
    }
    if summary.n == 0 {
        return failures;
    }
    let max_ms = MAX_PLAUSIBLE_FRAMES * frame_ms;
    // Written so that a NaN median fails.
    let plausible = summary.p50_ms > 0.0 && summary.p50_ms <= max_ms;
    if !plausible {
        failures.push(GateFailure::Implausible {
            side,
            p50_ms: summary.p50_ms,
            max_ms,
        });
    }
    let spread_ms = summary.p95_ms - summary.min_ms;
    let min_ms = MIN_SPREAD_FRAMES * frame_ms;
    if spread_ms.is_nan() || spread_ms < min_ms {
        failures.push(GateFailure::TooLittleSpread {
            side,
            spread_ms,
            min_ms,
        });
    }
    failures
}

/// True if the capture's negotiated frame rate differs from `refresh_hz` by
/// more than 5% of `refresh_hz`: then one frame, the gate's threshold, is
/// probably not the monitor's.
#[must_use]
pub fn refresh_mismatch(negotiated_hz: f64, refresh_hz: f64) -> bool {
    (negotiated_hz - refresh_hz).abs() > 0.05 * refresh_hz
}

/// The refresh rate the gate uses, and where it came from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefreshRate {
    /// Refresh rate, in Hz.
    pub hz: f64,
    /// True if the capture's negotiated rate, not a flag, supplied it.
    pub negotiated: bool,
}

/// The `--refresh-hz` flag if given (taken as given: the CLI validates it),
/// else the capture's negotiated rate if it is finite and positive, else
/// `None`.
#[must_use]
pub fn refresh_rate(flag: Option<f64>, negotiated: Option<f64>) -> Option<RefreshRate> {
    if let Some(hz) = flag {
        return Some(RefreshRate {
            hz,
            negotiated: false,
        });
    }
    negotiated
        .filter(|hz| hz.is_finite() && *hz > 0.0)
        .map(|hz| RefreshRate {
            hz,
            negotiated: true,
        })
}

#[cfg(test)]
mod tests;
