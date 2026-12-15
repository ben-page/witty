//! One measured block: launch a fresh target, settle, calibrate, sample and
//! stop it.

use std::sync::atomic::Ordering;
use std::time::Duration;

use rand::Rng;

use super::{
    Alive, BlockResult, Launch, MeasureError, MeasureOptions, MonotonicNs, Progress, SampleTimes,
    even,
};
use crate::probe::{Clock, FrameSource, Keyboard, Probe, ProbeConfig, ProbeError, TimedSample};

/// Everything a block needs besides its target.
pub(super) struct Ports<'a, S, K, C, R> {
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

impl<'a, S, K, C, R> Ports<'a, S, K, C, R> {
    /// The ports of one run, with the clock pair taken now: `compare` calls
    /// this once, so every block shares one offset.
    pub(super) fn new(
        source: &'a mut S,
        keyboard: &'a mut K,
        time: &'a C,
        options: &'a MeasureOptions,
        rng: &'a mut R,
        progress: &'a mut dyn FnMut(Progress<'_>),
    ) -> Self {
        Self {
            source,
            keyboard,
            time,
            options,
            rng,
            progress,
            clock: MonotonicNs::now(),
        }
    }
}

impl<S: FrameSource, K: Keyboard, C: Clock, R: Rng> Ports<'_, S, K, C, R> {
    /// One block on a fresh instance of `target`; it is stopped (dropped)
    /// before this returns, on every path.
    pub(super) fn block<L: Launch>(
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
        let calibrated = loop {
            running.check_alive().map_err(exited)?;
            match probe.calibrate() {
                Ok(calibrated) => break calibrated,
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
        let region = calibrated.region();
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
        let timed = match probe.sample_timed(calibrated, self.rng, &mut alive) {
            Err(ProbeError::TargetUnresponsive { timeouts, samples }) => {
                // The samples taken before the stall are still a result:
                // they reach the trace and the progress report.
                report_samples(self.clock, &mut *self.progress, running, label, &samples);
                return Err(probe_error(ProbeError::TargetUnresponsive {
                    timeouts,
                    samples,
                }));
            }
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
        let samples = report_samples(self.clock, &mut *self.progress, running, label, &timed);
        Ok(BlockResult {
            region,
            samples,
            evicted,
        })
    }
}

/// Records `timed` in the target's trace, reports it as sampled and returns
/// the latencies. Runs after sampling, so writing the log never delays a key.
fn report_samples<A: Alive>(
    clock: MonotonicNs,
    progress: &mut dyn FnMut(Progress<'_>),
    running: &mut A,
    label: &str,
    timed: &[TimedSample],
) -> Vec<Option<Duration>> {
    let samples: Vec<Option<Duration>> = timed.iter().map(TimedSample::latency).collect();
    let anchors: Vec<SampleTimes> = timed.iter().map(|t| clock.sample(t)).collect();
    if let Err(error) = running.record_samples(&anchors) {
        progress(Progress::NotSaved {
            label,
            error: &error,
        });
    }
    progress(Progress::Sampled {
        label,
        samples: &samples,
    });
    samples
}

#[cfg(test)]
mod stop_tests;
#[cfg(test)]
mod tests;
