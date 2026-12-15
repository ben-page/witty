use std::sync::atomic::AtomicU64;

use crossbeam_channel::{Sender, unbounded};

use super::*;
use crate::probe::Prober;
use crate::probe::test_support::{
    QUICK_STALL, TIMEOUT, WAIT, advance, cooling_on, nothing_ran, reporting, settle_to, stuck_on,
    test_clock,
};

/// Two probers, A and B, waiting up to `timeout` on one guard over a clock the test sets; its millisecond counter.
/// The guard reads no mount table: at [`QUICK_STALL`] a table read could time out and add a stuck worker.
fn two_probers(timeout: Duration) -> (Prober, Prober, Arc<AtomicU64>) {
    let (clock, ms) = test_clock();
    let guard = ProbeGuard::without_mounts(clock);
    let a = Prober::with_guard(timeout, guard.clone());
    let b = Prober::with_guard(timeout, guard);
    (a, b, ms)
}

#[test]
fn a_path_stuck_in_one_prober_is_refused_by_the_other() {
    let (mut a, mut b, _) = two_probers(TIMEOUT);
    let gate = stuck_on(&mut a, "/m/a");
    let (ran, seen) = unbounded();
    let r = reporting(&mut b, "/m/a/HEAD", &ran);
    assert!(
        matches!(&r, Err(ProbeError::Blocked(s)) if s == "/m/a"),
        "{r:?}"
    );
    nothing_ran(&seen);
    reporting(&mut b, "/m/b", &ran).expect("a path elsewhere answers");
    assert_eq!(seen.recv_timeout(WAIT).ok().as_deref(), Some("/m/b"));
    drop(gate);
}

#[test]
fn a_cool_down_set_in_one_prober_holds_in_the_other() {
    let (mut a, mut b, clock) = two_probers(TIMEOUT);
    drop(stuck_on(&mut a, "/m/a"));
    a.await_returns(WAIT);
    cooling_on(&b.run("/m/a", || ()), "/m/a");
    advance(&clock, COOL_DOWN_START);
    assert_eq!(
        a.cooling(),
        1,
        "the expired entry waits for an answer in time"
    );
    b.run("/m/a", || ())
        .expect("the path runs once the cool-down passes");
    assert_eq!(a.cooling(), 0, "B's answer ended the entry for A too");
}

#[test]
fn the_stuck_cap_counts_both_probers() {
    let (mut a, mut b, _) = two_probers(QUICK_STALL);
    let half = MAX_STUCK_PROBES / 2;
    let mut gates_a: Vec<Sender<()>> = (0..half)
        .map(|i| stuck_on(&mut a, &format!("/a/{i}")))
        .collect();
    let gates_b: Vec<Sender<()>> = (0..half)
        .map(|i| stuck_on(&mut b, &format!("/b/{i}")))
        .collect();
    assert_eq!(a.stuck(), MAX_STUCK_PROBES);
    assert_eq!(b.stuck(), MAX_STUCK_PROBES);
    a.set_timeout(TIMEOUT);
    b.set_timeout(TIMEOUT);
    let (ran, seen) = unbounded();
    for (name, p) in [("A", &mut a), ("B", &mut b)] {
        let r = reporting(p, "/elsewhere", &ran);
        assert!(
            matches!(r, Err(ProbeError::Full(n)) if n == MAX_STUCK_PROBES),
            "{name}: {r:?}"
        );
    }
    nothing_ran(&seen);
    drop(gates_a.pop());
    settle_to(&mut a, MAX_STUCK_PROBES - 1);
    reporting(&mut b, "/elsewhere", &ran).expect("one release in A frees a call in B");
    assert_eq!(seen.recv_timeout(WAIT).ok().as_deref(), Some("/elsewhere"));
    drop((gates_a, gates_b));
    assert!(
        b.settle(WAIT),
        "every stuck worker ends once its gate opens"
    );
}

#[test]
fn dropping_one_prober_keeps_its_stuck_calls_refused() {
    let (mut a, mut b, _) = two_probers(TIMEOUT);
    let gate = stuck_on(&mut a, "/m/a");
    drop(a);
    let (ran, seen) = unbounded();
    let r = reporting(&mut b, "/m/a", &ran);
    assert!(
        matches!(&r, Err(ProbeError::Blocked(s)) if s == "/m/a"),
        "{r:?}"
    );
    nothing_ran(&seen);
    drop(gate);
}
