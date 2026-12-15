//! Test helpers for the probers, shared by `probe/tests.rs` and `probe/guard/tests.rs`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};

use super::guard::Clock;
use super::{ProbeError, Prober};

/// Long enough that a healthy probe on a fresh worker answers inside it on a loaded machine (a gated stall times
/// out at any deadline).
pub(crate) const TIMEOUT: Duration = Duration::from_millis(250);
/// For a test that stalls sixteen probes: short, so they stay fast.
pub(crate) const QUICK_STALL: Duration = Duration::from_millis(5);
/// Long enough that a missing message is a bug, not a slow machine.
pub(crate) const WAIT: Duration = Duration::from_secs(5);
/// One step of a test clock.
pub(crate) const MS: Duration = Duration::from_millis(1);

/// A probe on `path` that reports on `ran` if its closure runs.
pub(crate) fn reporting(
    p: &mut Prober,
    path: &str,
    ran: &Sender<String>,
) -> Result<(), ProbeError> {
    let (ran, name) = (ran.clone(), path.to_owned());
    p.run(path, move || {
        let _ = ran.send(name);
    })
}

/// `p` with a probe stuck on `path`; the gate that holds it.
pub(crate) fn stuck_on(p: &mut Prober, path: &str) -> Sender<()> {
    let gate = p.stall_under(path);
    let r = p.run(path, || ());
    assert!(
        matches!(r, Err(ProbeError::TimedOut(t)) if t == p.timeout),
        "{r:?}"
    );
    gate
}

/// Settles `p` in short waits until `left` stuck workers remain; the others never end, so one
/// `settle(WAIT)` would always spend all of `WAIT`.
pub(crate) fn settle_to(p: &mut Prober, left: usize) {
    let deadline = Instant::now() + WAIT;
    while p.stuck() > left && Instant::now() < deadline {
        p.settle(Duration::from_millis(10));
    }
    assert_eq!(p.stuck(), left, "the released worker ended");
}

pub(crate) fn nothing_ran(ran: &Receiver<String>) {
    assert_eq!(ran.try_recv().ok(), None, "a refused probe's closure ran");
}

/// A clock the test sets: a base instant plus the milliseconds in the returned counter.
pub(crate) fn test_clock() -> (Clock, Arc<AtomicU64>) {
    let (base, ms) = (Instant::now(), Arc::new(AtomicU64::new(0)));
    let at = Arc::clone(&ms);
    let clock: Clock = Arc::new(move || base + Duration::from_millis(at.load(Ordering::SeqCst)));
    (clock, ms)
}

/// A prober on a clock the test sets: `base` plus the milliseconds in the returned counter.
pub(crate) fn clocked(timeout: Duration) -> (Prober, Arc<AtomicU64>) {
    let (clock, ms) = test_clock();
    (Prober::with_clock(timeout, clock), ms)
}

pub(crate) fn advance(clock: &AtomicU64, by: Duration) {
    clock.fetch_add(
        u64::try_from(by.as_millis()).expect("ms fit"),
        Ordering::SeqCst,
    );
}

pub(crate) fn cooling_on(r: &Result<(), ProbeError>, path: &str) {
    assert!(
        matches!(r, Err(ProbeError::Cooling(s)) if s == path),
        "{r:?}"
    );
}
