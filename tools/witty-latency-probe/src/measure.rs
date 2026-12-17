//! Measurement orchestration: one measured block, and an A/B comparison of
//! two targets.
//!
//! A block launches a fresh target, lets it settle, calibrates (retrying up
//! to [`MeasureOptions::calibration_attempts`] times when the target reacted
//! but the region was unstable or too large), samples in the region
//! calibration found, and stops the target. [`run`] is one block;
//! [`compare`] alternates blocks of A and B. Both are generic over the probe's
//! ports and over [`Launch`], so they are tested with fakes; the composition
//! root (`main.rs` and `linux.rs`, and the live test) passes the real
//! capture, keyboard, clock and [`Launcher`](crate::target::Launcher), which
//! implements [`Launch`] in its own module.
//!
//! Safety guarantees:
//! - Sampling only ever uses the region a successful calibration returned in
//!   the same block.
//! - Each block checks that every target process is still running right
//!   before calibrating, again right before sampling, and right before every
//!   sample key
//!   ([`Probe::sample_while`](crate::probe::Probe::sample_while));
//!   once one has exited, nothing more is typed. Only a key racing the exit
//!   can still land elsewhere.
//! - A target that dies *during* calibration, or one that loses focus while
//!   still running, isn't detected directly. Calibration stops on its first
//!   round that sees no change (one stray `.` at most), and sampling stops
//!   after [`ProbeConfig::max_consecutive_timeouts`] timeouts in a row
//!   ([`ProbeError::TargetUnresponsive`]), so only that many keys can go to
//!   another window.
//! - Keys that reach the probe's own terminal fail calibration: the binary
//!   turns echo off there while it measures ([`crate::tty::EchoOff`]), so the
//!   terminal shows no change and calibration ends with `NothingChanged`. A
//!   binary in the background can't turn echo off; it warns, and there this
//!   does not hold.

use std::time::Duration;

use rand::Rng;

use crate::frame::Region;
use crate::gate::{self, Gate};
use crate::probe::{Clock, FrameSource, Keyboard, ProbeConfig, ProbeError};
use crate::stats::{self, Summary};
use crate::target::TargetError;

mod anchor;
mod block;
mod error;
mod launch;

pub use anchor::{MonotonicNs, SampleTimes};
pub use error::MeasureError;
pub use launch::{Alive, Launch};

use block::Ports;

/// How each block runs.
#[derive(Debug, Clone)]
pub struct MeasureOptions {
    /// Probe tuning; `samples` is the count per block, rounded up to even
    /// (see [`even`]). Its `cancel` flag is also checked before each launch.
    pub probe: ProbeConfig,
    /// Pause after launching, for the window to map and take focus (and for
    /// the compositor to pick up a just-created virtual keyboard).
    pub settle: Duration,
    /// Launch targets maximized.
    pub maximized: bool,
    /// Calibration attempts per block, at least one. A failed attempt is
    /// retried only if the target reacted to every key
    /// ([`ProbeError::target_reacted`]), never after
    /// [`ProbeError::NothingChanged`] or a cancel. So a block types at most
    /// attempts x `calibration_rounds` x 2 keys during calibration (18 by
    /// default). Every attempt before the last saw each of its `.` keys show
    /// a change.
    pub calibration_attempts: usize,
}

impl Default for MeasureOptions {
    fn default() -> Self {
        Self {
            probe: ProbeConfig::default(),
            settle: Duration::from_millis(1500),
            maximized: true,
            calibration_attempts: 3,
        }
    }
}

/// How a comparison runs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompareOptions {
    /// Blocks per target; A and B alternate, so `2 * blocks` blocks run.
    pub blocks: usize,
    /// Display refresh rate; one frame (`1000 / refresh_hz` ms) is the gate.
    pub refresh_hz: f64,
}

/// The outcome of one block.
#[derive(Debug, Clone, PartialEq)]
pub struct BlockResult {
    /// The screen region calibration found.
    pub region: Region,
    /// One entry per sample: the latency, or `None` for a timeout.
    pub samples: Vec<Option<Duration>>,
    /// Frames the capture dropped (its queue was full) while the block awaited
    /// a sample key's change ([`TimedSample::evicted`](crate::probe::TimedSample::evicted),
    /// summed). Drops at any other time delay no sample and are not counted.
    pub evicted: u64,
}

/// The outcome of a comparison.
#[derive(Debug, Clone, PartialEq)]
pub struct CompareReport {
    /// Target A's summary over all its blocks.
    pub a: Summary,
    /// Target B's summary over all its blocks.
    pub b: Summary,
    /// Target A's samples, blocks in order.
    pub samples_a: Vec<Option<Duration>>,
    /// Target B's samples, blocks in order.
    pub samples_b: Vec<Option<Duration>>,
    /// Target A's [`BlockResult::evicted`], summed over its blocks.
    pub evicted_a: u64,
    /// Target B's [`BlockResult::evicted`], summed over its blocks.
    pub evicted_b: u64,
    /// The gate's verdict on these samples ([`gate::evaluate`]).
    pub gate: Gate,
}

/// What a measurement is doing, for progress output.
#[derive(Debug, Clone, Copy)]
pub enum Progress<'a> {
    /// A block is starting its target.
    Launching {
        /// The target.
        label: &'a str,
        /// 1-based block number.
        block: usize,
        /// Total blocks.
        of: usize,
    },
    /// A calibration attempt failed in a way that is safe to retry; the
    /// next attempt is starting.
    Recalibrating {
        /// The target.
        label: &'a str,
        /// 1-based number of the attempt now starting (2 or more).
        attempt: usize,
        /// Total attempts allowed.
        of: usize,
        /// Why the previous attempt failed.
        cause: &'a ProbeError,
    },
    /// Calibration succeeded.
    Calibrated {
        /// The target.
        label: &'a str,
        /// The region found.
        region: Region,
    },
    /// A block finished sampling.
    Sampled {
        /// The target.
        label: &'a str,
        /// The block's samples.
        samples: &'a [Option<Duration>],
    },
    /// The block's trace could not be kept; its measurement stands.
    NotSaved {
        /// The target.
        label: &'a str,
        /// What failed.
        error: &'a TargetError,
    },
}

/// `n` rounded up to the next even number, so sampling (which alternates `.`
/// and Backspace) ends on Backspace and leaves no `.` behind. Saturates at
/// `usize::MAX`.
#[must_use]
pub fn even(n: usize) -> usize {
    n.saturating_add(n % 2)
}

/// Measures one target once: launch, settle, calibrate, sample, stop.
///
/// `samples` in `options.probe` is rounded up to even.
///
/// # Errors
/// See [`MeasureError`]. The target is stopped on every path.
pub fn run<S, K, C, L, R>(
    source: &mut S,
    keyboard: &mut K,
    clock: &C,
    target: &L,
    options: &MeasureOptions,
    rng: &mut R,
    progress: &mut dyn FnMut(Progress<'_>),
) -> Result<BlockResult, MeasureError>
where
    S: FrameSource,
    K: Keyboard,
    C: Clock,
    L: Launch,
    R: Rng,
{
    Ports::new(source, keyboard, clock, options, rng, progress).block(target, 1, 1)
}

/// Compares A and B: `blocks` blocks each, alternating A, B, A, B…, each
/// block on a freshly launched and calibrated target. The same capture and
/// keyboard serve every block.
///
/// # Errors
/// See [`MeasureError`]; the first failing block ends the comparison.
#[expect(
    clippy::too_many_arguments,
    reason = "the ports (capture, keyboard, clock), the two targets, the two option sets, the rng \
              and progress are each separate; grouping them would only add a wrapper type"
)]
pub fn compare<S, K, C, L, R>(
    source: &mut S,
    keyboard: &mut K,
    clock: &C,
    (a, b): (&L, &L),
    options: &MeasureOptions,
    compare_options: &CompareOptions,
    rng: &mut R,
    progress: &mut dyn FnMut(Progress<'_>),
) -> Result<CompareReport, MeasureError>
where
    S: FrameSource,
    K: Keyboard,
    C: Clock,
    L: Launch,
    R: Rng,
{
    let mut ports = Ports::new(source, keyboard, clock, options, rng, progress);
    let of = compare_options.blocks.saturating_mul(2);
    let (mut samples_a, mut samples_b) = (Vec::new(), Vec::new());
    let (mut evicted_a, mut evicted_b) = (0, 0);
    for round in 0..compare_options.blocks {
        let block = ports.block(a, 2 * round + 1, of)?;
        samples_a.extend(block.samples);
        evicted_a += block.evicted;
        let block = ports.block(b, 2 * round + 2, of)?;
        samples_b.extend(block.samples);
        evicted_b += block.evicted;
    }
    Ok(CompareReport {
        a: stats::summarize(&samples_a),
        b: stats::summarize(&samples_b),
        evicted_a,
        evicted_b,
        gate: gate::evaluate(
            gate::Measured {
                samples: &samples_a,
                evicted: evicted_a,
            },
            gate::Measured {
                samples: &samples_b,
                evicted: evicted_b,
            },
            compare_options.refresh_hz,
        ),
        samples_a,
        samples_b,
    })
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
