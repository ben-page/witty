//! Test helpers for the probers, shared by their tests and, with feature `testing`, by the tests of the crates that use
//! them. Setup failures panic: they mean the test is wrong.
#![allow(
    clippy::expect_used,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};

use super::{Clock, ProbeError, ProbeGuard, Prober};
use crate::{MountTable, PlatformError};

/// Long enough that a healthy probe on a fresh worker answers inside it on a loaded machine (a gated stall times
/// out at any deadline).
pub const TIMEOUT: Duration = Duration::from_millis(250);
/// For a test that stalls sixteen probes: short, so they stay fast.
pub const QUICK_STALL: Duration = Duration::from_millis(5);
/// Long enough that a missing message is a bug, not a slow machine.
pub const WAIT: Duration = Duration::from_secs(5);
/// One step of a test clock.
pub const MS: Duration = Duration::from_millis(1);

/// A probe on `path` that reports on `ran` if its closure runs.
pub fn reporting(p: &mut Prober, path: &str, ran: &Sender<String>) -> Result<(), ProbeError> {
    let (ran, name) = (ran.clone(), path.to_owned());
    p.run(path, move || {
        let _ = ran.send(name);
    })
}

/// `p` with a probe stuck on `path`; the gate that holds it.
pub fn stuck_on(p: &mut Prober, path: &str) -> Sender<()> {
    let gate = p.stall_under(path);
    let r = p.run(path, || ());
    assert!(
        matches!(r, Err(ProbeError::TimedOut(t)) if t == p.timeout),
        "{r:?}"
    );
    gate
}

/// `p` with a probe stuck on the canonical `path`, which takes its mount when the guard has a table; the gate that
/// holds it.
pub fn stuck_canonical(p: &mut Prober, path: &str) -> Sender<()> {
    let gate = p.stall_under(path);
    let r = p.run_canonical(path, || ());
    assert!(
        matches!(r, Err(ProbeError::TimedOut(t)) if t == p.timeout),
        "{r:?}"
    );
    gate
}

/// Settles `p` in short waits until `left` stuck workers remain; the others never end, so one
/// `settle(WAIT)` would always spend all of `WAIT`.
pub fn settle_to(p: &mut Prober, left: usize) {
    let deadline = Instant::now() + WAIT;
    while p.stuck() > left && Instant::now() < deadline {
        p.settle(Duration::from_millis(10));
    }
    assert_eq!(p.stuck(), left, "the released worker ended");
}

/// Asserts that no closure reported on `ran`.
pub fn nothing_ran(ran: &Receiver<String>) {
    assert_eq!(ran.try_recv().ok(), None, "a refused probe's closure ran");
}

/// A clock the test sets: a base instant plus the milliseconds in the returned counter.
pub fn test_clock() -> (Clock, Arc<AtomicU64>) {
    let (base, ms) = (Instant::now(), Arc::new(AtomicU64::new(0)));
    let at = Arc::clone(&ms);
    let clock: Clock = Arc::new(move || base + Duration::from_millis(at.load(Ordering::SeqCst)));
    (clock, ms)
}

/// A prober on a clock the test sets: `base` plus the milliseconds in the returned counter.
pub fn clocked(timeout: Duration) -> (Prober, Arc<AtomicU64>) {
    let (clock, ms) = test_clock();
    (Prober::with_clock(timeout, clock), ms)
}

/// Moves the clock of [`test_clock`] or [`clocked`] forward by `by`.
pub fn advance(clock: &AtomicU64, by: Duration) {
    clock.fetch_add(
        u64::try_from(by.as_millis()).expect("ms fit"),
        Ordering::SeqCst,
    );
}

/// A mount table that always answers the same points.
pub struct FixedMounts(pub Vec<String>);

impl MountTable for FixedMounts {
    fn mount_points(&self) -> Result<Vec<String>, PlatformError> {
        Ok(self.0.clone())
    }
}

/// A guard over a table of `points`, on a clock the test sets.
pub fn guard_over(points: &[&str]) -> ProbeGuard {
    let table = FixedMounts(points.iter().map(|&p| p.to_owned()).collect());
    ProbeGuard::with_clock(Arc::new(table), test_clock().0)
}

/// Asserts that `r` is a refusal because `path` is cooling down.
pub fn cooling_on(r: &Result<(), ProbeError>, path: &str) {
    assert!(
        matches!(r, Err(ProbeError::Cooling(s)) if s == path),
        "{r:?}"
    );
}
