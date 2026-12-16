//! A stuck call on a canonical path refuses its mount: the longest mount point its path lies under, compared by
//! equality. A path as given refuses only itself.

use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use super::*;
use crate::probe::test_support::{
    TIMEOUT, WAIT, cooling_on, nothing_ran, reporting, settle_to, stuck_canonical, stuck_on,
    test_clock,
};
use crate::probe::{MOUNT_TABLE_KEY, Prober};
use crate::{MountTable, PlatformError};
use crossbeam_channel::unbounded;

/// The mount points of the fake tables: `/m/inner` is nested in `/m`, and `/mx` shares its prefix.
const MOUNTS: &[&str] = &["/", "/m", "/mx", "/m/inner"];

/// A mount table that answers `points`, or an error when there are none; it counts its reads.
struct FakeTable {
    /// The answer: the points, or `None` for a table that cannot be read. The test may change it.
    points: Mutex<Option<Vec<String>>>,
    /// How many times it was read.
    reads: AtomicUsize,
}

impl FakeTable {
    fn new(points: Option<&[&str]>) -> Arc<Self> {
        Arc::new(Self {
            points: Mutex::new(points.map(|ps| ps.iter().map(|&p| p.to_owned()).collect())),
            reads: AtomicUsize::new(0),
        })
    }

    /// Makes every later read fail.
    fn break_it(&self) {
        *self.points.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

impl MountTable for FakeTable {
    fn mount_points(&self) -> Result<Vec<String>, PlatformError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let points = self
            .points
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        points.ok_or_else(|| PlatformError::Io {
            context: "reading the mount table",
            path: "/proc/self/mountinfo".into(),
            source: io::Error::other("unreadable"),
        })
    }
}

/// A prober waiting up to [`TIMEOUT`] on a guard over `table` and a clock the test sets.
fn on_table(table: &Arc<FakeTable>) -> Prober {
    let (clock, _) = test_clock();
    let mounts: Arc<dyn MountTable> = Arc::clone(table) as Arc<dyn MountTable>;
    Prober::with_guard(TIMEOUT, ProbeGuard::with_clock(mounts, clock))
}

/// Refused by the path rule: `on` is the stuck call's path.
fn blocked_on(r: &Result<(), ProbeError>, on: &str) {
    assert!(matches!(r, Err(ProbeError::Blocked(s)) if s == on), "{r:?}");
}

/// Refused by the mount rule: `on` is the stuck call's mount point.
fn mount_blocked_on(r: &Result<(), ProbeError>, on: &str) {
    assert!(
        matches!(r, Err(ProbeError::MountBlocked(s)) if s == on),
        "{r:?}"
    );
}

fn answers(p: &mut Prober, path: &str) {
    let (ran, seen) = unbounded();
    reporting(p, path, &ran).unwrap_or_else(|e| panic!("{path} answers: {e}"));
    assert_eq!(seen.recv_timeout(WAIT).ok().as_deref(), Some(path));
}

#[test]
fn a_stuck_call_refuses_every_path_on_its_mount() {
    let table = FakeTable::new(Some(MOUNTS));
    let mut p = on_table(&table);
    let gate = stuck_canonical(&mut p, "/m/a/HEAD");
    assert_eq!(table.reads(), 1, "the timeout read the table");
    let (ran, seen) = unbounded();
    mount_blocked_on(&reporting(&mut p, "/m/b/HEAD", &ran), "/m");
    nothing_ran(&seen);
    assert_eq!(
        p.stuck(),
        1,
        "the refused call never ran, so it is not stuck"
    );
    drop(gate);
}

#[test]
fn a_sibling_with_a_shared_prefix_is_another_mount() {
    let table = FakeTable::new(Some(MOUNTS));
    let mut p = on_table(&table);
    let gate = stuck_canonical(&mut p, "/m/a/HEAD");
    answers(&mut p, "/mx/a");
    drop(gate);
}

#[test]
fn a_nested_mount_is_not_refused() {
    let table = FakeTable::new(Some(MOUNTS));
    let mut p = on_table(&table);
    let gate = stuck_canonical(&mut p, "/m/a/HEAD");
    answers(&mut p, "/m/inner/a");
    drop(gate);
}

#[test]
fn a_stuck_root_call_leaves_other_mounts_alone() {
    let table = FakeTable::new(Some(MOUNTS));
    let mut p = on_table(&table);
    let gate = stuck_canonical(&mut p, "/r/HEAD");
    let (ran, seen) = unbounded();
    mount_blocked_on(&reporting(&mut p, "/s/HEAD", &ran), "/");
    nothing_ran(&seen);
    answers(&mut p, "/m/a");
    drop(gate);
}

#[test]
fn a_path_as_given_takes_no_mount() {
    let table = FakeTable::new(Some(MOUNTS));
    let mut p = on_table(&table);
    let gate = stuck_on(&mut p, "/m/a/HEAD");
    assert_eq!(
        table.reads(),
        0,
        "a path as given (perhaps through a symlink) never reads the table"
    );
    answers(&mut p, "/m/b");
    let (ran, seen) = unbounded();
    blocked_on(&reporting(&mut p, "/m/a/HEAD", &ran), "/m/a/HEAD");
    nothing_ran(&seen);
    drop(gate);
}

#[test]
fn a_relative_key_never_takes_a_mount() {
    let table = FakeTable::new(Some(MOUNTS));
    let mut p = on_table(&table);
    let gate = stuck_canonical(&mut p, "git");
    assert_eq!(
        table.reads(),
        0,
        "a relative key's timeout never reads the table"
    );
    answers(&mut p, "/m/a");
    let (ran, seen) = unbounded();
    blocked_on(&reporting(&mut p, "git", &ran), "git");
    nothing_ran(&seen);
    drop(gate);
}

#[test]
fn the_mount_is_free_once_the_call_returns() {
    let table = FakeTable::new(Some(MOUNTS));
    let mut p = on_table(&table);
    drop(stuck_canonical(&mut p, "/m/a/HEAD"));
    assert!(p.settle(WAIT), "the released call returned");
    answers(&mut p, "/m/b");
    cooling_on(&p.run("/m/a/HEAD", || ()), "/m/a/HEAD");
}

#[test]
fn a_table_that_cannot_be_read_falls_back_to_the_path() {
    let table = FakeTable::new(None);
    let mut p = on_table(&table);
    let gate = stuck_canonical(&mut p, "/m/a/HEAD");
    assert_eq!(table.reads(), 1, "the timeout read the table");
    answers(&mut p, "/m/b");
    let (ran, seen) = unbounded();
    blocked_on(&reporting(&mut p, "/m/a/HEAD", &ran), "/m/a/HEAD");
    nothing_ran(&seen);
    drop(gate);
}

#[test]
fn a_stuck_table_read_costs_one_deadline_then_falls_back() {
    let table = FakeTable::new(Some(&["/"]));
    let mut p = on_table(&table);
    let table_gate = p.stall_under(MOUNT_TABLE_KEY);
    let started = Instant::now();
    let first = stuck_canonical(&mut p, "/n/a");
    assert_eq!(p.stuck(), 2, "the call and the table read are stuck");
    assert!(
        started.elapsed() >= 2 * TIMEOUT,
        "the call and the table read each waited a deadline"
    );
    let second = stuck_canonical(&mut p, "/n/x");
    assert_eq!(
        p.stuck(),
        3,
        "the stuck table read refused the second read at once"
    );
    answers(&mut p, "/n/y");
    drop((first, second, table_gate));
}

#[test]
fn a_table_read_that_fails_keeps_the_last_table() {
    let table = FakeTable::new(Some(MOUNTS));
    let mut p = on_table(&table);
    let on_m = stuck_canonical(&mut p, "/m/a/HEAD");
    table.break_it();
    let on_mx = stuck_canonical(&mut p, "/mx/a/HEAD");
    assert_eq!(table.reads(), 2, "each timeout read the table");
    let (ran, seen) = unbounded();
    mount_blocked_on(&reporting(&mut p, "/m/b", &ran), "/m");
    blocked_on(&reporting(&mut p, "/mx/a/HEAD", &ran), "/mx/a/HEAD");
    nothing_ran(&seen);
    answers(&mut p, "/mx/b");
    drop((on_m, on_mx));
}

#[test]
fn a_stuck_walk_takes_no_mount_from_an_older_table() {
    let table = FakeTable::new(Some(&["/", "/m"]));
    let mut p = on_table(&table);
    let on_m = stuck_canonical(&mut p, "/m/a/HEAD");
    // `/mx` is mounted after that read, and the next read fails: by the old table it is on `/`.
    table.break_it();
    let (gate, held) = crossbeam_channel::bounded::<()>(0);
    let r: Result<(), _> = p.run_walk("/l", move |walk| {
        walk.step("/mx/a")?;
        let _ = held.recv();
        Ok(())
    });
    assert!(matches!(r, Err(ProbeError::TimedOut(_))), "{r:?}");
    assert_eq!(table.reads(), 2, "each timeout read the table");
    blocked_on(&p.run("/mx/a", || ()), "/mx/a");
    answers(&mut p, "/mx/b");
    answers(&mut p, "/r");
    drop((on_m, gate));
}

#[test]
fn a_walk_that_moves_on_after_a_refused_table_read_takes_no_mount() {
    let table = FakeTable::new(Some(&["/", "/m"]));
    let (clock, _) = test_clock();
    let guard = ProbeGuard::with_clock(Arc::clone(&table) as Arc<dyn MountTable>, clock);
    let mut p = Prober::with_guard(TIMEOUT, guard.with_max_stuck(2));
    let on_m = stuck_canonical(&mut p, "/m/a/HEAD");
    // `/mx` is mounted after that read. This timeout fills the guard, so its own read is refused.
    let (go, gate) = crossbeam_channel::bounded::<()>(0);
    let (end, held) = crossbeam_channel::bounded::<()>(0);
    let (told, stepped) = unbounded();
    let r: Result<(), _> = p.run_walk("/l", move |walk| {
        walk.step("/mx/a")?;
        let _ = gate.recv();
        let _ = told.send(walk.step("/mx/a/b"));
        let _ = held.recv();
        Ok(())
    });
    assert!(matches!(r, Err(ProbeError::TimedOut(_))), "{r:?}");
    assert_eq!(table.reads(), 1, "the second read was refused");
    drop(go);
    let step = stepped.recv_timeout(WAIT).expect("the walk steps");
    assert!(step.is_ok(), "{step:?}");
    drop(on_m);
    settle_to(&mut p, 1);
    // By the old table `/mx` is on `/`.
    answers(&mut p, "/r");
    answers(&mut p, "/mx/b");
    blocked_on(&p.run("/mx/a/b", || ()), "/mx/a/b");
    drop(end);
}
