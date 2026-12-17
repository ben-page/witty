//! Deterministic fakes for the probe's ports.
//!
//! A [`FakeScreen`] is shared (`Rc<RefCell>`) between a [`FakeSource`] and a
//! [`FakeKeyboard`]. Every visible tap schedules a change, a toggle (XOR) of
//! a spot's pixels stamped `t0 + delay`, so a `Dot` draws the spot and the
//! following `Backspace` erases it. Like a real source, [`FakeSource`] delivers
//! changes in order and only once they have "arrived": a change stamped later
//! than `now + timeout` stays queued and `next_frame` returns `Ok(None)`.
//! Nothing ever sleeps; every call returns at once. A [`FakeClock`] stands in
//! for time: its `sleep` only records and advances it.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{Clock, FrameSource, Key, Keyboard, ProbeError};
use crate::frame::{Frame, Region};

/// Screen width of the fake, in pixels.
pub const WIDTH: u32 = 100;
/// Screen height of the fake, in pixels.
pub const HEIGHT: u32 = 50;
/// The noise pixel, far from every spot the tests type into.
pub const NOISE: Region = Region {
    x: 0,
    y: 0,
    w: 1,
    h: 1,
};
/// How long after a tap the tap-triggered noise change is stamped.
const NOISE_AT: Duration = Duration::from_millis(1);
/// How long before `t0` a stale tap's early change is stamped.
const STALE_BY: Duration = Duration::from_millis(1);
/// Tick frames a single test may consume before the fake assumes the probe
/// is polling forever and panics (so a bug fails instead of hanging).
const MAX_TICKS: usize = 10_000;

/// A scheduled toggle of `region`, arriving at `at`.
struct Change {
    at: Instant,
    region: Region,
}

/// The simulated screen plus a log of every key typed.
pub struct FakeScreen {
    /// Pair `k` (the `k`-th `Dot` and the `Backspace` after it) toggles `spots[k % len]`.
    pub spots: Vec<Region>,
    /// Tap-to-change delay; `None` means no tap ever shows.
    pub delay: Option<Duration>,
    /// `(tap index, delay)`: that tap uses this delay instead of `delay`.
    pub slow_taps: Vec<(usize, Duration)>,
    /// `(tap index, lag)`: that tap reports a `t0` backdated by `lag`, as if
    /// the probe thread stalled for `lag` right after typing.
    pub lagged_taps: Vec<(usize, Duration)>,
    /// Tap indices preceded by a stale change: a toggle of that tap's spot
    /// stamped just before `t0` that arrives only after the tap, like a frame
    /// rendered before the key but delivered late.
    pub stale_taps: Vec<usize>,
    /// Every `n`-th tap (1-based) has no visible effect.
    pub drop_every: Option<usize>,
    /// Tap-triggered noise: each tap first schedules a toggle of [`NOISE`].
    pub noise: bool,
    /// Timer-driven noise, independent of typing: every source call first
    /// toggles [`NOISE`], and `next_frame` returns that frame at once. Tick
    /// frames are stamped with the latest tap's `t0`, so the fake's clock
    /// never advances: a source flooding frames forever.
    pub ticking: bool,
    /// `(tap index, flag)`: that tap sets `flag` after it is typed, like a
    /// cancel arriving mid-run.
    pub cancel_at_tap: Option<(usize, Arc<AtomicBool>)>,
    /// Taps at this index and later show nothing: the target stopped
    /// answering.
    pub dead_after: Option<usize>,
    /// Every key tapped, in order.
    pub log: Vec<Key>,
    shown: Frame,
    pending: VecDeque<Change>,
    last_t0: Instant,
    /// The stamp the latest frame handed out by either source method carried.
    last_stamp: Instant,
    ticks: usize,
}

impl FakeScreen {
    /// A blank screen where every pair toggles `spot` after `delay`.
    pub fn new(spot: Region, delay: Option<Duration>) -> Self {
        let now = Instant::now();
        Self {
            spots: vec![spot],
            delay,
            slow_taps: Vec::new(),
            lagged_taps: Vec::new(),
            stale_taps: Vec::new(),
            drop_every: None,
            noise: false,
            ticking: false,
            cancel_at_tap: None,
            dead_after: None,
            log: Vec::new(),
            shown: Frame {
                width: WIDTH,
                height: HEIGHT,
                stride: WIDTH * 4,
                data: vec![0; (WIDTH * 4 * HEIGHT) as usize].into(),
                captured_at: now,
            },
            pending: VecDeque::new(),
            last_t0: now,
            last_stamp: now,
            ticks: 0,
        }
    }

    /// Wraps the screen and returns a source and keyboard sharing it.
    pub fn rig(self) -> (Rc<RefCell<FakeScreen>>, FakeSource, FakeKeyboard) {
        let screen = Rc::new(RefCell::new(self));
        let source = FakeSource {
            screen: Rc::clone(&screen),
        };
        let keyboard = FakeKeyboard {
            screen: Rc::clone(&screen),
        };
        (screen, source, keyboard)
    }

    fn toggle(&mut self, r: Region) {
        let stride = self.shown.stride as usize;
        for y in r.y..r.y + r.h {
            let start = y as usize * stride + r.x as usize * 4;
            for b in &mut Arc::make_mut(&mut self.shown.data)[start..start + r.w as usize * 4] {
                *b ^= 0xFF;
            }
        }
    }

    fn snapshot(&self, captured_at: Instant) -> Frame {
        let mut frame = self.shown.clone();
        frame.captured_at = captured_at;
        frame
    }

    /// Toggles the noise pixel if ticking; returns the tick frame.
    fn tick(&mut self) -> Option<Frame> {
        if !self.ticking {
            return None;
        }
        self.ticks += 1;
        assert!(self.ticks <= MAX_TICKS, "probe polled the source forever");
        self.toggle(NOISE);
        self.last_stamp = self.last_t0;
        Some(self.snapshot(self.last_t0))
    }

    /// Changes scheduled but not yet delivered.
    pub fn pending_changes(&self) -> usize {
        self.pending.len()
    }

    fn lookup(list: &[(usize, Duration)], index: usize) -> Option<Duration> {
        list.iter().find(|(i, _)| *i == index).map(|(_, d)| *d)
    }

    fn tap(&mut self, key: Key) -> Instant {
        let index = self.log.len();
        self.log.push(key);
        let now = Instant::now();
        let t0 = match Self::lookup(&self.lagged_taps, index) {
            Some(lag) => now.checked_sub(lag).expect("lag fits before boot"),
            None => now,
        };
        self.last_t0 = t0;
        if self.dead_after.is_some_and(|dead| index >= dead) {
            return t0;
        }
        let spot = self.spots[(index / 2) % self.spots.len()];
        if self.stale_taps.contains(&index) {
            self.pending.push_back(Change {
                at: t0
                    .checked_sub(STALE_BY)
                    .expect("stale stamp fits before boot"),
                region: spot,
            });
        }
        let Some(delay) = Self::lookup(&self.slow_taps, index).or(self.delay) else {
            return t0;
        };
        if self
            .drop_every
            .is_some_and(|n| (index + 1).is_multiple_of(n))
        {
            return t0;
        }
        if self.noise {
            self.pending.push_back(Change {
                at: t0 + NOISE_AT,
                region: NOISE,
            });
        }
        self.pending.push_back(Change {
            at: t0 + delay,
            region: spot,
        });
        t0
    }
}

/// [`FrameSource`] over a shared [`FakeScreen`].
pub struct FakeSource {
    screen: Rc<RefCell<FakeScreen>>,
}

impl FrameSource for FakeSource {
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, ProbeError> {
        let mut screen = self.screen.borrow_mut();
        if let Some(frame) = screen.tick() {
            return Ok(Some(frame));
        }
        let arrived_by = Instant::now() + timeout;
        match screen.pending.front() {
            Some(change) if change.at <= arrived_by => {}
            _ => return Ok(None),
        }
        let Some(change) = screen.pending.pop_front() else {
            return Ok(None);
        };
        screen.toggle(change.region);
        screen.last_stamp = change.at;
        Ok(Some(screen.snapshot(change.at)))
    }

    fn current(&mut self, _timeout: Duration) -> Result<Frame, ProbeError> {
        let mut screen = self.screen.borrow_mut();
        // The newest drained change's stamp, else the tick's, else the stamp
        // last returned: an idle screen shows the frame it showed before.
        screen.tick();
        while let Some(change) = screen.pending.pop_front() {
            screen.toggle(change.region);
            screen.last_stamp = change.at;
        }
        Ok(screen.snapshot(screen.last_stamp))
    }
}

/// Evictions [`EvictingSource`] reports for the time before each key.
pub const DROPS_BEFORE_A_KEY: u64 = 100;

/// A source that drops frames while `sampling` is set: one per frame asked for
/// while a change is awaited, and [`DROPS_BEFORE_A_KEY`] before each key, when
/// the probe pauses and then drains with `current`. The test can also bump the
/// counter itself.
pub struct EvictingSource {
    inner: FakeSource,
    /// What [`FrameSource::evicted_frames`] returns.
    pub evicted: Rc<Cell<u64>>,
    /// Whether the source drops frames now.
    pub sampling: Rc<Cell<bool>>,
    /// The part of `evicted` that was dropped while a change was awaited.
    pub while_awaited: Rc<Cell<u64>>,
}

impl EvictingSource {
    /// Wraps `inner`; nothing is dropped until `sampling` is set.
    pub fn new(inner: FakeSource) -> Self {
        Self {
            inner,
            evicted: Rc::default(),
            sampling: Rc::default(),
            while_awaited: Rc::default(),
        }
    }
}

impl FrameSource for EvictingSource {
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>, ProbeError> {
        if self.sampling.get() {
            self.evicted.set(self.evicted.get() + 1);
            self.while_awaited.set(self.while_awaited.get() + 1);
        }
        self.inner.next_frame(timeout)
    }

    fn current(&mut self, timeout: Duration) -> Result<Frame, ProbeError> {
        if self.sampling.get() {
            self.evicted.set(self.evicted.get() + DROPS_BEFORE_A_KEY);
        }
        self.inner.current(timeout)
    }

    fn evicted_frames(&self) -> u64 {
        self.evicted.get()
    }
}

/// [`Keyboard`] over a shared [`FakeScreen`].
pub struct FakeKeyboard {
    screen: Rc<RefCell<FakeScreen>>,
}

impl Keyboard for FakeKeyboard {
    fn tap(&mut self, key: Key) -> Result<Instant, ProbeError> {
        let mut screen = self.screen.borrow_mut();
        let t0 = screen.tap(key);
        if let Some((index, flag)) = &screen.cancel_at_tap
            && screen.log.len() == index + 1
        {
            flag.store(true, Ordering::Relaxed);
        }
        Ok(t0)
    }
}

/// A [`Clock`] that never sleeps: `sleep` only records the request. It reads
/// the real clock plus `step` per earlier reading, so a test can make a
/// period end between two frames without waiting. (The fake screen's changes
/// are stamped in real time, so `sleep` must not move the clock.)
#[derive(Default)]
pub struct FakeClock {
    /// Added to the reading after each `now`, so successive readings differ.
    step: Duration,
    readings: Cell<u32>,
    slept: RefCell<Vec<Duration>>,
}

impl FakeClock {
    /// A clock whose every reading is `step` later than the one before.
    pub fn stepping(step: Duration) -> Self {
        Self {
            step,
            ..Self::default()
        }
    }

    /// The durations `sleep` was asked for, in order.
    pub fn slept(&self) -> Vec<Duration> {
        self.slept.borrow().clone()
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        let n = self.readings.get();
        self.readings.set(n + 1);
        Instant::now() + self.step * n
    }

    fn sleep(&self, duration: Duration) {
        self.slept.borrow_mut().push(duration);
    }
}
