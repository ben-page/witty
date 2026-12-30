//! The measurement algorithm: calibration and sampling over two ports.
//!
//! [`FrameSource`] supplies captured frames and [`Keyboard`] injects keys. The
//! algorithm only sees these traits, so it is tested with fakes; the real
//! adapters (screencast capture, virtual keyboard) live in other modules and
//! are wired together by the composition root (`main.rs` and `linux.rs`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rand::{Rng, RngExt as _};

use crate::frame::{Frame, Region, diff_bbox, region_differs};

mod error;

pub use error::{KeyboardError, ProbeError, SourceError};

/// Port: a stream of captured frames of the screen.
///
/// Contract for implementations:
/// - Both methods block the calling thread for at most about `timeout`.
/// - [`next_frame`](FrameSource::next_frame) returns frames in arrival order
///   and never returns a frame twice; every frame it returns is newer than any
///   frame returned before by either method.
/// - [`current`](FrameSource::current) returns the most recent frame. When
///   nothing newer has arrived (an idle screen, where compositors send no
///   frames), that may be a copy of a frame already returned, with its
///   original `captured_at`.
/// - `captured_at` is the instant the frame arrived in this process, on the
///   same clock as [`Keyboard::tap`].
/// - Errors mean the source is broken (stream gone, bad format), not that no
///   frame arrived; the probe aborts on them.
/// - The probe calls it from one thread only; it need not be `Send` or `Sync`.
pub trait FrameSource {
    /// Blocks up to `timeout` for a frame newer than any previously returned.
    ///
    /// Returns `Ok(None)` on timeout. A zero `timeout` returns an already
    /// queued frame, if any, without waiting.
    ///
    /// # Errors
    /// [`ProbeError::Source`] if the capture stream failed.
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, ProbeError>;

    /// Discards queued frames and returns the most recent one (waits up to
    /// `timeout` if none has arrived yet).
    ///
    /// If no frame arrived since the last call to either method, this is a
    /// copy of the most recent frame already returned (same `captured_at`).
    ///
    /// # Errors
    /// [`ProbeError::Source`] if the capture stream failed or no frame ever
    /// arrived within `timeout`.
    fn current(&mut self, timeout: Duration) -> Result<Frame, ProbeError>;

    /// How many frames the source has dropped so far because the probe fell
    /// behind (a drop-oldest queue). Sources that never drop report 0.
    fn evicted_frames(&self) -> u64 {
        0
    }
}

/// The only keys the probe ever types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// `.`: a visible, harmless character.
    Dot,
    /// Backspace: erases the `.` again.
    Backspace,
}

/// Port: a keyboard that types into whatever window has focus.
///
/// Contract for implementations:
/// - [`tap`](Keyboard::tap) presses and releases the key and flushes both
///   events as one unit, so no key is ever left held, even if the probe stops
///   right after a tap.
/// - It blocks only as long as writing the events takes.
/// - The probe calls it from one thread only; it need not be `Send` or `Sync`.
pub trait Keyboard {
    /// Press + release + sync as one unit; returns the instant just before the
    /// press was written.
    ///
    /// # Errors
    /// [`ProbeError::Keyboard`] if the events could not be written.
    fn tap(&mut self, key: Key) -> Result<Instant, ProbeError>;
}

/// One sample: its two ends, on the clock of [`Keyboard::tap`] and
/// [`Frame::captured_at`], and the frames dropped in between.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimedSample {
    /// The instant [`Keyboard::tap`] returned: just before the key was written.
    pub injected: Instant,
    /// The `captured_at` of the first frame whose region changed; `None` for a
    /// timeout.
    pub seen: Option<Instant>,
    /// Frames the source dropped from just before the key was written until
    /// the wait for its change ended. Frames dropped before that are left out:
    /// they delay no sample, as the queue is emptied before each key anyway.
    pub evicted: u64,
}

impl TimedSample {
    /// The sample's latency (`seen - injected`), or `None` for a timeout.
    #[must_use]
    pub fn latency(&self) -> Option<Duration> {
        self.seen
            .map(|seen| seen.saturating_duration_since(self.injected))
    }
}

/// The screen region a successful [`Probe::calibrate`] found.
///
/// Sampling takes this type, so it can only run on a region that calibration
/// returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calibrated(Region);

impl Calibrated {
    /// The calibrated region.
    #[must_use]
    pub fn region(&self) -> Region {
        self.0
    }

    /// A region taken as calibrated, for tests that sample without calibrating.
    #[cfg(test)]
    pub(crate) fn assumed(region: Region) -> Self {
        Self(region)
    }
}

/// Tuning for a probe run.
#[derive(Debug, Clone)]
pub struct ProbeConfig {
    /// Number of samples to take.
    pub samples: usize,
    /// Shortest random pause before each sample.
    pub gap_min: Duration,
    /// Longest random pause before each sample.
    pub gap_max: Duration,
    /// How long to wait for a change before counting a timeout.
    pub timeout: Duration,
    /// Calibration rounds; at least one is always run.
    pub calibration_rounds: usize,
    /// Largest share of the screen (0..=1) the calibrated region may cover.
    pub max_region_fraction: f64,
    /// Quiet time around each calibration round, letting the screen settle.
    pub settle: Duration,
    /// When set to `true`, the probe stops before typing anything further and
    /// returns [`ProbeError::Cancelled`].
    pub cancel: Option<Arc<AtomicBool>>,
    /// Sampling stops with [`ProbeError::TargetUnresponsive`] after this many
    /// timeouts in a row (a success resets the count), since the target has
    /// likely crashed or lost focus and keys may be going elsewhere. Fewer
    /// timeouts in a row are recorded as usual. `0` disables the check.
    pub max_consecutive_timeouts: usize,
}

impl Default for ProbeConfig {
    fn default() -> Self {
        Self {
            samples: 200,
            gap_min: Duration::from_millis(50),
            gap_max: Duration::from_millis(150),
            timeout: Duration::from_millis(500),
            calibration_rounds: 3,
            max_region_fraction: 0.05,
            settle: Duration::from_millis(300),
            cancel: None,
            max_consecutive_timeouts: 5,
        }
    }
}

/// Port: time. The probe reads the clock and pauses only through this, so a
/// test can run its waits without sleeping.
pub trait Clock {
    /// The current instant.
    fn now(&self) -> Instant;
    /// Blocks the calling thread for `duration`.
    fn sleep(&self, duration: Duration);
}

/// [`Clock`] over the operating system's monotonic clock and `thread::sleep`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

/// The measurement algorithm, borrowing its three ports for one run.
pub struct Probe<'a, S: FrameSource, K: Keyboard, C: Clock> {
    /// Where frames come from.
    pub source: &'a mut S,
    /// Where keys go.
    pub keyboard: &'a mut K,
    /// Where time comes from.
    pub clock: &'a C,
    /// Tuning.
    pub config: ProbeConfig,
}

impl<S: FrameSource, K: Keyboard, C: Clock> Probe<'_, S, K, C> {
    /// Finds the screen region that typing changes.
    ///
    /// Each of the `calibration_rounds` rounds waits `settle`, grabs the
    /// current frame, types `.`, waits up to `timeout` for the first frame
    /// that differs, records the changed box, then types Backspace and drains
    /// frames for `settle`. The result is the union of the boxes.
    ///
    /// Then comes a quiet check: without typing, it takes the current frame
    /// and watches frames for `settle`. If anything inside the region changes,
    /// the region isn't (only) the typed text. It could be a spinner, progress
    /// bar or clock that changed first in every round and so produced stable,
    /// overlapping boxes. Changes elsewhere on screen are ignored, so an
    /// animated desktop panel can't fail calibration. A change that happens
    /// only in step with typing can't be told apart from the typed text.
    ///
    /// Safety: if a round sees no change, nothing more is typed (not even
    /// Backspace), since the `.` may have gone to an unknown window.
    ///
    /// # Errors
    /// - [`ProbeError::NothingChanged`] if a round saw no change.
    /// - [`ProbeError::RoundsDisagree`] if two rounds' boxes don't overlap.
    /// - [`ProbeError::ChangedWithoutTyping`] if the region changed during the
    ///   quiet check.
    /// - [`ProbeError::RegionTooLarge`] if the union covers more than
    ///   `max_region_fraction` of the screen.
    /// - [`ProbeError::Cancelled`] if the cancel flag was set before a round.
    /// - Port errors, unchanged.
    pub fn calibrate(&mut self) -> Result<Calibrated, ProbeError> {
        let rounds = self.config.calibration_rounds.max(1);
        let mut boxes: Vec<Region> = Vec::with_capacity(rounds);
        let mut screen_pixels = 0;
        for _ in 0..rounds {
            self.clock.sleep(self.config.settle);
            self.check_cancel()?;
            let before = self.source.current(self.config.timeout)?;
            screen_pixels = u64::from(before.width) * u64::from(before.height);
            let t0 = self.keyboard.tap(Key::Dot)?;
            let Some(bbox) = self.wait_for(t0, before, diff_bbox)? else {
                return Err(ProbeError::NothingChanged);
            };
            boxes.push(bbox);
            self.keyboard.tap(Key::Backspace)?;
            self.drain(self.config.settle)?;
        }

        let stable = boxes
            .iter()
            .enumerate()
            .all(|(i, a)| boxes[i + 1..].iter().all(|b| a.overlaps(b)));
        if !stable {
            return Err(ProbeError::RoundsDisagree(boxes));
        }
        // At least one round ran and every round pushed a box, so `reduce` is
        // `Some`; the fallback error is unreachable but avoids a panic path.
        let union = boxes
            .into_iter()
            .reduce(|a, b| a.union(&b))
            .ok_or(ProbeError::NothingChanged)?;
        #[expect(
            clippy::cast_precision_loss,
            reason = "pixel counts are far below 2^52, so the conversion is exact"
        )]
        let fraction = union.area() as f64 / screen_pixels as f64;
        if fraction > self.config.max_region_fraction {
            return Err(ProbeError::RegionTooLarge {
                percent: fraction * 100.0,
                max_percent: self.config.max_region_fraction * 100.0,
            });
        }
        if self.changes_without_typing(union)? {
            return Err(ProbeError::ChangedWithoutTyping(union));
        }
        Ok(Calibrated(union))
    }

    /// Quiet check: true if `region` changes within `settle` while nothing is
    /// typed. Polls at least once, so even a zero `settle` looks at the frame
    /// that is queued.
    fn changes_without_typing(&mut self, region: Region) -> Result<bool, ProbeError> {
        let reference = self.source.current(self.config.timeout)?;
        let deadline = self.clock.now() + self.config.settle;
        loop {
            let remaining = deadline.saturating_duration_since(self.clock.now());
            let Some(frame) = self.source.next_frame(remaining)? else {
                return Ok(false);
            };
            if region_differs(&reference, &frame, region) {
                return Ok(true);
            }
            if self.clock.now() >= deadline {
                return Ok(false);
            }
        }
    }

    /// Alternates Dot/Backspace; returns one entry per sample (None = timeout).
    ///
    /// Before each sample it pauses a uniform random gap in
    /// `[gap_min, gap_max]`, then grabs the current frame, which also discards
    /// late frames from an earlier timed-out sample. The latency runs from the
    /// tap to the first frame stamped at or after the tap whose pixels inside
    /// `region` differ; changes outside `region` are ignored, and a frame
    /// stamped before the tap only replaces the reference frame. A sample with no such frame within
    /// `timeout` is recorded as `None`, never dropped, unless
    /// `max_consecutive_timeouts` of them come in a row: then sampling stops,
    /// as the target is no longer reacting and keys may be going elsewhere.
    ///
    /// Takes the [`Calibrated`] region [`calibrate`](Self::calibrate) returned.
    /// [`sample_while`](Self::sample_while) does the same, but also stops as
    /// soon as the target is gone.
    ///
    /// # Errors
    /// - [`ProbeError::Cancelled`] if the cancel flag was set before a sample;
    ///   nothing further is typed.
    /// - [`ProbeError::TargetUnresponsive`] right after the
    ///   `max_consecutive_timeouts`-th timeout in a row; nothing further is
    ///   typed. It carries the samples taken so far.
    /// - Port errors, unchanged.
    pub fn sample(
        &mut self,
        calibrated: Calibrated,
        rng: &mut impl Rng,
    ) -> Result<Vec<Option<Duration>>, ProbeError> {
        self.sample_while(calibrated, rng, &mut || true)
    }

    /// [`sample`](Self::sample) with a liveness guard: `alive` is called
    /// immediately before each tap, and when it returns `false` sampling
    /// stops without typing that key, since the key would go to whichever
    /// window has focus now.
    ///
    /// # Errors
    /// As for [`sample`](Self::sample), plus [`ProbeError::TargetGone`] when
    /// `alive` returns `false`.
    pub fn sample_while(
        &mut self,
        calibrated: Calibrated,
        rng: &mut impl Rng,
        alive: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<Option<Duration>>, ProbeError> {
        let samples = self.sample_timed(calibrated, rng, alive)?;
        Ok(samples.iter().map(TimedSample::latency).collect())
    }

    /// [`sample_while`](Self::sample_while), keeping for each sample the
    /// instant the key was written, the instant its change was seen, and how
    /// many frames were dropped during the wait.
    ///
    /// # Errors
    /// As for [`sample_while`](Self::sample_while).
    pub fn sample_timed(
        &mut self,
        calibrated: Calibrated,
        rng: &mut impl Rng,
        alive: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<TimedSample>, ProbeError> {
        let region = calibrated.region();
        let mut samples = Vec::with_capacity(self.config.samples);
        let mut timeouts_in_a_row = 0;
        for i in 0..self.config.samples {
            self.clock
                .sleep(random_gap(self.config.gap_min, self.config.gap_max, rng));
            self.check_cancel()?;
            let key = if i % 2 == 0 { Key::Dot } else { Key::Backspace };
            let before = self.source.current(self.config.timeout)?;
            if !alive() {
                return Err(ProbeError::TargetGone);
            }
            let evicted_before = self.source.evicted_frames();
            let injected = self.keyboard.tap(key)?;
            let seen = self.wait_for(injected, before, |reference, f| {
                region_differs(reference, f, region).then_some(f.captured_at)
            })?;
            let evicted = self.source.evicted_frames().saturating_sub(evicted_before);
            timeouts_in_a_row = if seen.is_some() {
                0
            } else {
                timeouts_in_a_row + 1
            };
            samples.push(TimedSample {
                injected,
                seen,
                evicted,
            });
            let limit = self.config.max_consecutive_timeouts;
            if limit > 0 && timeouts_in_a_row >= limit {
                return Err(ProbeError::TargetUnresponsive {
                    timeouts: timeouts_in_a_row,
                    samples,
                });
            }
        }
        Ok(samples)
    }

    /// Returns `Err(Cancelled)` if the cancel flag is set.
    fn check_cancel(&self) -> Result<(), ProbeError> {
        // A lone flag guarding no other data: relaxed ordering is enough.
        let cancelled = self
            .config
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed));
        if cancelled {
            Err(ProbeError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Feeds frames to `matches(reference, frame)` until it returns `Some`,
    /// or until `timeout` (measured from `t0`) has passed, giving `None`.
    ///
    /// `reference` starts as `before`, the frame taken just before the tap. A
    /// frame stamped before `t0` can't be a response to the tap (it was
    /// rendered earlier and delivered late), so it isn't offered to `matches`:
    /// it becomes the new reference, and the wait goes on. So does a frame of
    /// another size than the reference (the target was resized): its pixels
    /// can't be compared with the reference's, and the resize isn't a
    /// response to the tap. The limit: after a resize, a later redraw in the
    /// region at the new size counts as the response, and the region's
    /// coordinates are still those from before the resize.
    ///
    /// The deadline has passed when the source has nothing more within the
    /// remaining time, when a frame is stamped after it (so a late change is
    /// never measured as a latency above `timeout`), or when the wall clock
    /// passes it after a non-matching frame (so a flood of frames can't keep
    /// the wait going). At least one `next_frame` call is made, so a frame
    /// already queued is still seen if this thread stalled past the deadline.
    fn wait_for<T>(
        &mut self,
        t0: Instant,
        before: Frame,
        mut matches: impl FnMut(&Frame, &Frame) -> Option<T>,
    ) -> Result<Option<T>, ProbeError> {
        let deadline = t0 + self.config.timeout;
        let mut reference = before;
        loop {
            let remaining = deadline.saturating_duration_since(self.clock.now());
            let Some(frame) = self.source.next_frame(remaining)? else {
                return Ok(None);
            };
            if frame.captured_at > deadline {
                return Ok(None);
            }
            if !frame.same_size(&reference) || frame.captured_at < t0 {
                reference = frame;
            } else if let Some(found) = matches(&reference, &frame) {
                return Ok(Some(found));
            }
            if self.clock.now() >= deadline {
                return Ok(None);
            }
        }
    }

    /// Discards frames for `period`, returning early if the source goes quiet.
    fn drain(&mut self, period: Duration) -> Result<(), ProbeError> {
        let deadline = self.clock.now() + period;
        loop {
            let remaining = deadline.saturating_duration_since(self.clock.now());
            if remaining.is_zero() || self.source.next_frame(remaining)?.is_none() {
                return Ok(());
            }
        }
    }
}

/// A uniform random pause in `[min, max]` (bounds in either order), at
/// microsecond resolution.
fn random_gap(min: Duration, max: Duration, rng: &mut impl Rng) -> Duration {
    let micros = |d: Duration| u64::try_from(d.as_micros()).unwrap_or(u64::MAX);
    let (lo, hi) = (micros(min.min(max)), micros(min.max(max)));
    Duration::from_micros(rng.random_range(lo..=hi))
}

#[cfg(test)]
pub(crate) mod fakes;

#[cfg(test)]
mod tests;
