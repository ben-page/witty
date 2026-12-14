use std::thread::{self, ThreadId};
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, unbounded};

use super::*;

/// Long enough that a healthy probe on a fresh worker answers inside it on a loaded machine (a gated stall times
/// out at any deadline).
const TIMEOUT: Duration = Duration::from_millis(250);
/// For a test that stalls sixteen probes: short, so they stay fast.
const QUICK_STALL: Duration = Duration::from_millis(5);
/// Long enough that a missing message is a bug, not a slow machine.
const WAIT: Duration = Duration::from_secs(5);

fn worker_id(p: &mut Prober, path: &str) -> Result<ThreadId, ProbeError> {
    p.run(path, || thread::current().id())
}

/// A probe on `path` that reports on `ran` if its closure runs.
fn reporting(p: &mut Prober, path: &str, ran: &Sender<String>) -> Result<(), ProbeError> {
    let (ran, name) = (ran.clone(), path.to_owned());
    p.run(path, move || {
        let _ = ran.send(name);
    })
}

/// `p` with a probe stuck on `path`; the gate that holds it.
fn stuck_on(p: &mut Prober, path: &str) -> Sender<()> {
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
fn settle_to(p: &mut Prober, left: usize) {
    let deadline = Instant::now() + WAIT;
    while p.stuck() > left && Instant::now() < deadline {
        p.settle(Duration::from_millis(10));
    }
    assert_eq!(p.stuck(), left, "the released worker ended");
}

fn nothing_ran(ran: &Receiver<String>) {
    assert_eq!(ran.try_recv().ok(), None, "a refused probe's closure ran");
}

#[test]
fn a_probe_gives_its_value_on_one_kept_worker() {
    let mut p = Prober::new(TIMEOUT);
    let first = worker_id(&mut p, "/a").expect("first probe");
    let second = worker_id(&mut p, "/b").expect("second probe");
    assert_eq!(first, second, "both probes ran on the kept worker");
    assert_ne!(
        first,
        thread::current().id(),
        "a probe runs off the caller's thread"
    );
    let name = p.run("/a", || thread::current().name().map(str::to_owned));
    assert_eq!(
        name.expect("name probe").as_deref(),
        Some("jetty-ctx-probe")
    );
    assert_eq!(p.stuck(), 0);
}

#[test]
fn the_timeout_is_clamped_to_a_millisecond_and_a_day() {
    assert_eq!(
        Prober::new(Duration::ZERO).timeout,
        Duration::from_millis(1)
    );
    assert_eq!(Prober::new(Duration::MAX).timeout, Duration::from_hours(24));
    assert_eq!(Prober::new(TIMEOUT).timeout, TIMEOUT);
    assert_eq!(PROBE_TIMEOUT, Duration::from_secs(1));
    assert_eq!(MAX_STUCK_PROBES, 16);
}

#[test]
fn a_stuck_probe_is_abandoned_and_the_next_runs_on_a_new_worker() {
    let mut p = Prober::new(TIMEOUT);
    let first = worker_id(&mut p, "/warm").expect("warm-up probe");
    let gate = p.stall_under("/mnt/a");
    let r = worker_id(&mut p, "/mnt/a");
    assert!(
        matches!(r, Err(ProbeError::TimedOut(t)) if t == TIMEOUT),
        "{r:?}"
    );
    assert_eq!(p.stuck(), 1);
    let next = worker_id(&mut p, "/elsewhere").expect("probe after the stuck one");
    assert_ne!(next, first, "the next probe runs on a new worker");
    drop(gate);
}

#[test]
fn a_path_under_a_stuck_probe_is_refused_at_once() {
    let mut p = Prober::new(TIMEOUT);
    let gate = stuck_on(&mut p, "/mnt/a");
    let (ran, seen) = unbounded();
    for path in ["/mnt/a", "/mnt/a/b"] {
        let started = Instant::now();
        let r = reporting(&mut p, path, &ran);
        assert!(
            matches!(&r, Err(ProbeError::Blocked(s)) if s == "/mnt/a"),
            "{path}: {r:?}"
        );
        assert!(
            started.elapsed() < TIMEOUT,
            "{path}: refused without waiting"
        );
    }
    reporting(&mut p, "/mnt/ab", &ran).expect("/mnt/ab only shares the prefix");
    assert_eq!(seen.recv_timeout(WAIT).ok().as_deref(), Some("/mnt/ab"));
    nothing_ran(&seen);
    assert_eq!(p.stuck(), 1);
    drop(gate);
}

#[test]
fn a_stuck_probe_that_returns_frees_its_path() {
    let mut p = Prober::new(TIMEOUT);
    let gate = stuck_on(&mut p, "/mnt/a");
    drop(gate);
    assert!(
        p.settle(WAIT),
        "the stuck worker ends once its probe returns"
    );
    assert_eq!(p.stuck(), 0);
    p.run("/mnt/a/b", || 7).expect("the freed path runs again");
}

#[test]
fn at_the_cap_every_probe_is_refused() {
    let mut p = Prober::new(QUICK_STALL);
    let mut gates: Vec<Sender<()>> = (0..MAX_STUCK_PROBES)
        .map(|i| stuck_on(&mut p, &format!("/s/{i}")))
        .collect();
    assert_eq!(p.stuck(), MAX_STUCK_PROBES);
    p.set_timeout(TIMEOUT);
    let (ran, seen) = unbounded();
    let r = reporting(&mut p, "/elsewhere", &ran);
    assert!(
        matches!(r, Err(ProbeError::Full(n)) if n == MAX_STUCK_PROBES),
        "{r:?}"
    );
    nothing_ran(&seen);
    drop(gates.pop());
    settle_to(&mut p, MAX_STUCK_PROBES - 1);
    reporting(&mut p, "/elsewhere", &ran).expect("a probe runs below the cap");
    assert_eq!(seen.recv_timeout(WAIT).ok().as_deref(), Some("/elsewhere"));
    drop(gates);
    assert!(
        p.settle(WAIT),
        "every stuck worker ends once its gate opens"
    );
}

#[test]
fn a_probe_that_panics_is_an_error_and_the_next_probe_runs() {
    let mut p = Prober::new(TIMEOUT);
    let first = worker_id(&mut p, "/a").expect("first probe");
    let r = p.run("/a", || -> u8 { panic!("probe says no") });
    assert!(
        matches!(&r, Err(ProbeError::Panicked(m)) if m == "probe says no"),
        "{r:?}"
    );
    let next = worker_id(&mut p, "/a").expect("the probe after a panic");
    assert_eq!(next, first, "the worker lives on after a panic");
    assert_eq!(p.stuck(), 0);
}

#[test]
fn dropping_a_prober_with_a_stuck_probe_does_not_wait() {
    let mut p = Prober::new(TIMEOUT);
    let gate = stuck_on(&mut p, "/mnt/a");
    let started = Instant::now();
    drop(p);
    assert!(
        started.elapsed() < WAIT,
        "the drop returned while a probe is still stuck"
    );
    drop(gate);
}

#[test]
fn under_means_whole_path_components() {
    assert!(is_under("/mnt/a", "/mnt/a"));
    assert!(is_under("/mnt/a/b", "/mnt/a"));
    assert!(
        !is_under("/mnt/ab", "/mnt/a"),
        "a shared prefix is not a parent"
    );
    assert!(!is_under("/mnt", "/mnt/a"));
    assert!(
        is_under("/mnt/a", "/mnt/a/"),
        "a trailing slash on the prefix is ignored"
    );
    assert!(
        is_under("/mnt/a/", "/mnt/a"),
        "a trailing slash on the path is ignored"
    );
    assert!(is_under("/mnt/a/b", "/mnt/a/"));
    assert!(!is_under("/mnt/ab", "/mnt/a/"));
    assert!(is_under("/x", "/"), "everything is under the root");
    assert!(is_under("/", "/"));
}
