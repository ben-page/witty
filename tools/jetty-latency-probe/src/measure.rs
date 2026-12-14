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
//!   sample key ([`Probe::sample_while`]); once one has exited, nothing more
//!   is typed. Only a key racing the exit can still land elsewhere.
//! - A target that dies *during* calibration, or one that loses focus while
//!   still running, isn't detected directly. Calibration stops on its first
//!   round that sees no change (one stray `.` at most), and sampling stops
//!   after [`ProbeConfig::max_consecutive_timeouts`] timeouts in a row
//!   ([`ProbeError::TargetUnresponsive`]), so only that many keys can go to
//!   another window.

use std::sync::atomic::Ordering;
use std::time::Duration;

use rand::Rng;

use crate::frame::Region;
use crate::gate::{self, Gate};
use crate::probe::{Clock, FrameSource, Keyboard, Probe, ProbeConfig, ProbeError, TimedSample};
use crate::stats::{self, Summary};
use crate::target::TargetError;

mod anchor;
mod error;
mod launch;

pub use anchor::{MonotonicNs, SampleTimes};
pub use error::MeasureError;
pub use launch::{Alive, Launch};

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
    /// [`ProbeError::NothingChanged`] or a cancel.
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
    /// Frames the capture dropped (its queue was full) during the block.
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
    /// Frames dropped during target A's blocks.
    pub evicted_a: u64,
    /// Frames dropped during target B's blocks.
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
    let mut ports = Ports {
        source,
        keyboard,
        time: clock,
        options,
        rng,
        progress,
        clock: MonotonicNs::now(),
    };
    ports.block(target, 1, 1)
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
    let mut ports = Ports {
        source,
        keyboard,
        time: clock,
        options,
        rng,
        progress,
        clock: MonotonicNs::now(),
    };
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
        gate: gate::evaluate(&samples_a, &samples_b, compare_options.refresh_hz),
        samples_a,
        samples_b,
    })
}

/// Everything a block needs besides its target.
struct Ports<'a, S, K, C, R> {
    source: &'a mut S,
    keyboard: &'a mut K,
    /// Where pauses and deadlines get their time.
    time: &'a C,
    options: &'a MeasureOptions,
    rng: &'a mut R,
    progress: &'a mut dyn FnMut(Progress<'_>),
    /// Converts the samples' instants for the latency trace; taken once at
    /// the start, so every block shares one offset.
    clock: MonotonicNs,
}

impl<S: FrameSource, K: Keyboard, C: Clock, R: Rng> Ports<'_, S, K, C, R> {
    /// One block on a fresh instance of `target`; it is stopped (dropped)
    /// before this returns, on every path.
    fn block<L: Launch>(
        &mut self,
        target: &L,
        block: usize,
        of: usize,
    ) -> Result<BlockResult, MeasureError> {
        let label = target.label();
        let cancelled = self
            .options
            .probe
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed));
        if cancelled {
            return Err(MeasureError::Cancelled);
        }
        (self.progress)(Progress::Launching { label, block, of });
        let mut running =
            target
                .launch(self.options.maximized)
                .map_err(|source| MeasureError::Launch {
                    label: label.to_owned(),
                    source,
                })?;
        let measured = self.measure(&mut running, label);
        // Stopped on every path; a failed copy of the trace's logs is
        // reported, and the measurement stands.
        if let Err(error) = running.stop() {
            (self.progress)(Progress::NotSaved {
                label,
                error: &error,
            });
        }
        measured
    }

    /// Settles, calibrates and samples the launched `running`.
    fn measure<A: Alive>(
        &mut self,
        running: &mut A,
        label: &str,
    ) -> Result<BlockResult, MeasureError> {
        self.time.sleep(self.options.settle);
        let exited = |source| MeasureError::TargetExited {
            label: label.to_owned(),
            source,
        };
        let probe_error = |source| match source {
            ProbeError::Cancelled => MeasureError::Cancelled,
            source => MeasureError::Probe {
                label: label.to_owned(),
                source,
            },
        };

        let mut probe = Probe {
            source: &mut *self.source,
            keyboard: &mut *self.keyboard,
            clock: self.time,
            config: ProbeConfig {
                samples: even(self.options.probe.samples),
                ..self.options.probe.clone()
            },
        };
        let attempts = self.options.calibration_attempts.max(1);
        let mut attempt = 1;
        let region = loop {
            running.check_alive().map_err(exited)?;
            match probe.calibrate() {
                Ok(region) => break region,
                Err(cause) if attempt < attempts && cause.target_reacted() => {
                    attempt += 1;
                    (self.progress)(Progress::Recalibrating {
                        label,
                        attempt,
                        of: attempts,
                        cause: &cause,
                    });
                }
                Err(e) => return Err(probe_error(e)),
            }
        };
        (self.progress)(Progress::Calibrated { label, region });
        running.check_alive().map_err(exited)?;
        // Checked right before every sample key: a target that exits (say,
        // Ctrl-C in its window) gets no more keys, nor does whatever window
        // takes focus after it.
        let mut gone = None;
        let mut alive = || match running.check_alive() {
            Ok(()) => true,
            Err(e) => {
                gone = Some(e);
                false
            }
        };
        // Only drops while keys are being typed count: the launch, settle,
        // calibration and teardown drops are not the sampling's.
        let evicted_before = probe.source.evicted_frames();
        let timed = match probe.sample_timed(region, self.rng, &mut alive) {
            Err(ProbeError::TargetGone) => {
                // `alive` said so, so it kept the reason; the fallback only
                // keeps the stop honest if it ever did not.
                return Err(gone
                    .take()
                    .map_or_else(|| probe_error(ProbeError::TargetGone), exited));
            }
            other => other.map_err(probe_error)?,
        };
        let evicted = probe.source.evicted_frames().saturating_sub(evicted_before);
        let samples: Vec<Option<Duration>> = timed.iter().map(TimedSample::latency).collect();
        // After sampling, so writing the log never delays a key.
        let anchors: Vec<SampleTimes> = timed.iter().map(|t| self.clock.sample(t)).collect();
        if let Err(error) = running.record_samples(&anchors) {
            (self.progress)(Progress::NotSaved {
                label,
                error: &error,
            });
        }
        (self.progress)(Progress::Sampled {
            label,
            samples: &samples,
        });
        Ok(BlockResult {
            region,
            samples,
            evicted,
        })
    }
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
