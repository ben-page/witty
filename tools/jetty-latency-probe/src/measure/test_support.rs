//! Fakes and helpers the `measure` tests share.

use std::cell::RefCell;
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::rc::Rc;
use std::time::Duration;

use super::{Alive, Launch, MeasureOptions, SampleTimes};
use crate::frame::Region;
use crate::probe::fakes::FakeScreen;
use crate::probe::{FrameSource, Key, ProbeConfig, ProbeError};
use crate::target::TargetError;

pub(super) const SPOT: Region = Region {
    x: 40,
    y: 10,
    w: 2,
    h: 3,
};

pub(super) type Log = Rc<RefCell<Vec<String>>>;
/// Each block's recorded samples, in block order.
pub(super) type Recorded = Rc<RefCell<Vec<Vec<SampleTimes>>>>;

/// A target that logs launches and drops, and sets the fake screen's
/// delay while it runs (`None`: typing never shows).
pub(super) struct FakeTarget {
    pub(super) label: &'static str,
    pub(super) delay: Option<Duration>,
    /// How many `check_alive` calls succeed; `None`: all of them.
    pub(super) alive_checks: Option<usize>,
    pub(super) screen: Rc<RefCell<FakeScreen>>,
    pub(super) log: Log,
    pub(super) recorded: Recorded,
}

pub(super) struct FakeRunning {
    pub(super) label: &'static str,
    pub(super) alive_checks: Option<usize>,
    pub(super) log: Log,
    pub(super) recorded: Recorded,
}

impl Launch for FakeTarget {
    type Running = FakeRunning;
    fn label(&self) -> &str {
        self.label
    }
    fn launch(&self, maximized: bool) -> Result<FakeRunning, TargetError> {
        assert!(maximized);
        self.screen.borrow_mut().delay = self.delay;
        self.log.borrow_mut().push(format!("launch {}", self.label));
        Ok(FakeRunning {
            label: self.label,
            alive_checks: self.alive_checks,
            log: Rc::clone(&self.log),
            recorded: Rc::clone(&self.recorded),
        })
    }
}

impl Alive for FakeRunning {
    fn check_alive(&mut self) -> Result<(), TargetError> {
        match &mut self.alive_checks {
            Some(0) => Err(TargetError::Exited {
                name: "gone".into(),
                status: ExitStatus::from_raw(0),
            }),
            Some(n) => {
                *n -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn record_samples(&mut self, samples: &[SampleTimes]) -> Result<(), TargetError> {
        self.recorded.borrow_mut().push(samples.to_vec());
        Ok(())
    }
}

impl Drop for FakeRunning {
    fn drop(&mut self) {
        self.log.borrow_mut().push(format!("drop {}", self.label));
    }
}

pub(super) fn options(samples: usize) -> MeasureOptions {
    MeasureOptions {
        probe: ProbeConfig {
            samples,
            gap_min: Duration::ZERO,
            gap_max: Duration::ZERO,
            settle: Duration::ZERO,
            ..ProbeConfig::default()
        },
        settle: Duration::ZERO,
        maximized: true,
        calibration_attempts: 3,
    }
}

#[allow(clippy::unnecessary_wraps)] // reads better in sample lists
pub(super) fn ms(v: u64) -> Option<Duration> {
    Some(Duration::from_millis(v))
}

pub(super) struct Rig {
    pub(super) screen: Rc<RefCell<FakeScreen>>,
    pub(super) source: crate::probe::fakes::FakeSource,
    pub(super) keyboard: crate::probe::fakes::FakeKeyboard,
    pub(super) log: Log,
    pub(super) recorded: Recorded,
}

impl Rig {
    pub(super) fn new() -> Self {
        let (screen, source, keyboard) = FakeScreen::new(SPOT, None).rig();
        Self {
            screen,
            source,
            keyboard,
            log: Log::default(),
            recorded: Recorded::default(),
        }
    }

    pub(super) fn target(&self, label: &'static str, delay: Option<Duration>) -> FakeTarget {
        FakeTarget {
            label,
            delay,
            alive_checks: None,
            screen: Rc::clone(&self.screen),
            log: Rc::clone(&self.log),
            recorded: Rc::clone(&self.recorded),
        }
    }

    pub(super) fn keys(&self) -> Vec<Key> {
        self.screen.borrow().log.clone()
    }
}

/// A source that counts the frames it hands out as evictions while `sampling`
/// is set, and whose counter the test can also bump from outside sampling.
pub(super) struct EvictingSource {
    pub(super) inner: crate::probe::fakes::FakeSource,
    pub(super) evicted: Rc<std::cell::Cell<u64>>,
    pub(super) sampling: Rc<std::cell::Cell<bool>>,
    pub(super) during_sampling: Rc<std::cell::Cell<u64>>,
}

impl EvictingSource {
    pub(super) fn tick(&self) {
        if self.sampling.get() {
            self.evicted.set(self.evicted.get() + 1);
            self.during_sampling.set(self.during_sampling.get() + 1);
        }
    }
}

impl FrameSource for EvictingSource {
    fn next_frame(&mut self, timeout: Duration) -> Result<Option<crate::frame::Frame>, ProbeError> {
        self.tick();
        self.inner.next_frame(timeout)
    }
    fn current(&mut self, timeout: Duration) -> Result<crate::frame::Frame, ProbeError> {
        self.tick();
        self.inner.current(timeout)
    }
    fn evicted_frames(&self) -> u64 {
        self.evicted.get()
    }
}

/// `injected=<ns> seen=<ns>` as its two numbers.
pub(super) fn parse_sample_line(line: &str) -> (u64, u64) {
    let (injected, seen) = line.split_once(' ').unwrap();
    (
        injected.strip_prefix("injected=").unwrap().parse().unwrap(),
        seen.strip_prefix("seen=").unwrap().parse().unwrap(),
    )
}
