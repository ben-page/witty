//! A walking call names each canonical path before it touches it, so a stuck one refuses the mount it really hangs on,
//! and an abandoned one that moves on takes its refusal with it.

use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};

use super::test_support::{
    MS, TIMEOUT, WAIT, cooling_on, guard_over, nothing_ran, reporting, settle_to, stuck_canonical,
    stuck_on,
};
use super::*;

/// The steps of a walk through the symlink `/home/u/nfs`, which leads to `/mnt/nfs`.
const THROUGH_THE_LINK: &[&str] = &["/home", "/home/u", "/home/u/nfs", "/mnt/nfs"];

/// A prober waiting up to [`TIMEOUT`] on a guard over a table of `points`.
fn on_mounts(points: &[&str]) -> Prober {
    Prober::with_guard(TIMEOUT, guard_over(points))
}

/// Owned copies of `steps`, for a walk's closure.
fn owned(steps: &[&str]) -> Vec<String> {
    steps.iter().map(|&s| s.to_owned()).collect()
}

/// `steps` followed by `last`.
fn then<'a>(steps: &[&'a str], last: &'a str) -> Vec<&'a str> {
    steps.iter().copied().chain([last]).collect()
}

/// A walk that outlived its deadline. Dropping it lets the walk return.
struct Stuck {
    /// Dropped, it lets the walk take its later steps.
    go: Sender<()>,
    /// What each later step answered.
    stepped: Receiver<Result<(), ProbeError>>,
    /// Holds the walk after its later steps, until it is dropped.
    _end: Sender<()>,
}

impl Stuck {
    /// Lets the walk go on and gives the answer of each of its `steps` later steps; it then sticks again.
    fn move_on(&mut self, steps: usize) -> Vec<Result<(), ProbeError>> {
        self.go = bounded(0).0;
        (0..steps)
            .map(|_| self.stepped.recv_timeout(WAIT).expect("the walk steps"))
            .collect()
    }
}

/// A walk on `path` abandoned after `steps`; once told to move on it takes the `later` steps and sticks again.
fn stuck_walk(p: &mut Prober, path: &str, steps: &[&str], later: &[&str]) -> Stuck {
    let ((go, gate), (end, held)) = (bounded::<()>(0), bounded::<()>(0));
    let (told, stepped) = unbounded();
    let (steps, later) = (owned(steps), owned(later));
    let r = p.run_walk(path, move |walk| {
        for s in &steps {
            walk.step(s)?;
        }
        // A gate never sends; its sender's drop opens it.
        let _ = gate.recv();
        for s in &later {
            let _ = told.send(walk.step(s));
        }
        let _ = held.recv();
        Ok(())
    });
    assert!(
        matches!(r, Err(ProbeError::TimedOut(t)) if t == TIMEOUT),
        "{r:?}"
    );
    Stuck {
        go,
        stepped,
        _end: end,
    }
}

/// Walks `steps` for `path`: what the walk gave, and the paths it was let touch.
fn walk(p: &mut Prober, path: &str, steps: &[&str]) -> (Result<(), ProbeError>, Vec<String>) {
    let (touch, touched) = unbounded();
    let steps = owned(steps);
    let r = p.run_walk(path, move |walk| {
        for s in steps {
            walk.step(&s)?;
            let _ = touch.send(s);
        }
        Ok(())
    });
    (r, touched.try_iter().collect())
}

/// Refused by the path rule: `on` is the path the stuck call stands at.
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

/// A call on `path` is refused by the mount rule for `on`, without running.
fn refused_for_mount(p: &mut Prober, path: &str, on: &str) {
    let (ran, seen) = unbounded();
    mount_blocked_on(&reporting(p, path, &ran), on);
    nothing_ran(&seen);
}

fn answers(p: &mut Prober, path: &str) {
    p.run(path, || ())
        .unwrap_or_else(|e| panic!("{path} answers: {e}"));
}

#[test]
fn a_walk_gives_its_value_or_its_own_refusal() {
    let mut p = on_mounts(&["/"]);
    let r = p.run_walk("/a", |walk| walk.step("/a").map(|()| 7));
    assert_eq!(r.expect("the walk answers"), 7);
    let r: Result<(), _> = p.run_walk("/a", |_| Err(ProbeError::Full(3)));
    assert!(matches!(r, Err(ProbeError::Full(3))), "{r:?}");
}

#[test]
fn a_walk_stuck_behind_a_symlink_takes_the_links_target_mount() {
    let mut p = on_mounts(&["/", "/home", "/mnt/nfs"]);
    let steps = then(THROUGH_THE_LINK, "/mnt/nfs/a");
    let stuck = stuck_walk(&mut p, "/home/u/nfs/a", &steps, &[]);
    answers(&mut p, "/home/u/b");
    refused_for_mount(&mut p, "/mnt/nfs/z", "/mnt/nfs");
    let (r, touched) = walk(
        &mut p,
        "/home/u/nfs/c",
        &then(THROUGH_THE_LINK, "/mnt/nfs/c"),
    );
    mount_blocked_on(&r, "/mnt/nfs");
    assert_eq!(
        touched,
        ["/home", "/home/u", "/home/u/nfs"],
        "refused at its step onto the mount"
    );
    drop(stuck);
}

#[test]
fn a_walk_stuck_on_the_mount_point_itself_refuses_what_lies_under_it() {
    let mut p = on_mounts(&["/", "/home", "/mnt/nfs"]);
    let stuck = stuck_walk(&mut p, "/home/u/nfs/a", THROUGH_THE_LINK, &[]);
    answers(&mut p, "/home/u/b");
    blocked_on(&p.run("/mnt/nfs/z", || ()), "/mnt/nfs");
    let (r, touched) = walk(&mut p, "/home/u/nfs/c", THROUGH_THE_LINK);
    blocked_on(&r, "/mnt/nfs");
    assert_eq!(touched, ["/home", "/home/u", "/home/u/nfs"]);
    drop(stuck);
}

#[test]
fn two_walks_on_one_dead_mount_hold_one_thread() {
    let mut p = on_mounts(&["/", "/home", "/mnt/nfs"]);
    let mut stuck = Vec::new();
    for i in 0..10 {
        let (path, target) = (format!("/home/u/nfs/{i}"), format!("/mnt/nfs/{i}"));
        let steps = then(THROUGH_THE_LINK, &target);
        if i == 0 {
            stuck.push(stuck_walk(&mut p, &path, &steps, &[]));
        } else {
            mount_blocked_on(&walk(&mut p, &path, &steps).0, "/mnt/nfs");
        }
    }
    assert_eq!(p.stuck(), 1);
}

#[test]
fn an_abandoned_walk_that_moves_on_takes_its_new_mount() {
    let mut p = on_mounts(&["/", "/mnt/a", "/mnt/b"]);
    let mut stuck = stuck_walk(&mut p, "/l", &["/mnt/a/1"], &["/mnt/b/1"]);
    refused_for_mount(&mut p, "/mnt/a/x", "/mnt/a");
    let stepped = stuck.move_on(1);
    assert!(matches!(stepped[..], [Ok(())]), "{stepped:?}");
    answers(&mut p, "/mnt/a/x");
    answers(&mut p, "/mnt/a/1");
    refused_for_mount(&mut p, "/mnt/b/x", "/mnt/b");
    assert_eq!(p.stuck(), 1, "the entry moved; it was not doubled");
    drop(stuck);
    assert!(p.settle(WAIT), "the released walk returned");
    answers(&mut p, "/mnt/b/x");
    cooling_on(&p.run("/mnt/b/1", || ()), "/mnt/b/1");
}

#[test]
fn a_walk_with_no_step_refuses_only_its_path() {
    let mut p = on_mounts(&["/", "/home", "/mnt/nfs"]);
    let stuck = stuck_walk(&mut p, "/home/u/nfs/a", &[], &[]);
    answers(&mut p, "/home/u/b");
    answers(&mut p, "/mnt/nfs/a");
    blocked_on(&p.run("/home/u/nfs/a/x", || ()), "/home/u/nfs/a");
    drop(stuck);
}

#[test]
fn an_abandoned_walks_first_step_takes_no_mount() {
    let mut p = on_mounts(&["/", "/mnt/a", "/mnt/b"]);
    drop(stuck_canonical(&mut p, "/mnt/a/1"));
    assert!(p.settle(WAIT), "the released call returned");
    // It named no path by its timeout, so no table was read for it: the last one may be older than its mount.
    let mut stuck = stuck_walk(&mut p, "/l", &[], &["/mnt/b/1"]);
    blocked_on(&p.run("/l", || ()), "/l");
    assert!(matches!(stuck.move_on(1)[..], [Ok(())]));
    answers(&mut p, "/l");
    answers(&mut p, "/mnt/b/x");
    blocked_on(&p.run("/mnt/b/1", || ()), "/mnt/b/1");
    drop(stuck);
}

#[test]
fn a_walk_stepping_on_its_own_stuck_path_is_not_refused() {
    let mut p = Prober::with_guard(
        TIMEOUT,
        guard_over(&["/", "/mnt/a", "/mnt/b"]).with_max_stuck(3),
    );
    let own = ["/mnt/a/1", "/mnt/a/1/x", "/mnt/a/2"];
    let mut stuck = stuck_walk(&mut p, "/l", &["/mnt/a/1"], &own);
    refused_for_mount(&mut p, "/mnt/a/x", "/mnt/a");
    let on_b = stuck_walk(&mut p, "/k", &["/mnt/b/1"], &[]);
    refused_for_mount(&mut p, "/mnt/b/x", "/mnt/b");
    let full = stuck_on(&mut p, "/z");
    let stepped = stuck.move_on(own.len());
    assert!(
        stepped.iter().all(Result::is_ok),
        "not for its path, its mount or the full guard: {stepped:?}"
    );
    blocked_on(&p.run("/mnt/a/2", || ()), "/mnt/a/2");
    drop((stuck, on_b, full));
}

#[test]
fn an_abandoned_walk_is_refused_at_a_step_onto_another_stuck_mount() {
    let mut p = on_mounts(&["/", "/mnt/a", "/mnt/b"]);
    let mut first = stuck_walk(&mut p, "/l", &["/mnt/a/1"], &["/mnt/b/2"]);
    let second = stuck_walk(&mut p, "/k", &["/mnt/b/1"], &[]);
    let stepped = first.move_on(1);
    mount_blocked_on(&stepped[0], "/mnt/b");
    drop(second);
    settle_to(&mut p, 1);
    refused_for_mount(&mut p, "/mnt/a/x", "/mnt/a");
    answers(&mut p, "/mnt/b/2");
    drop(first);
}

#[test]
fn a_walk_is_refused_at_its_step_onto_a_cooling_path() {
    let mut p = on_mounts(&["/", "/mnt/nfs"]);
    drop(stuck_walk(&mut p, "/l/a", &["/mnt/nfs/a"], &[]));
    assert!(p.settle(WAIT), "the released walk returned");
    let (r, touched) = walk(&mut p, "/l/a/b", &["/mnt/nfs", "/mnt/nfs/a/b"]);
    cooling_on(&r, "/mnt/nfs/a");
    assert_eq!(touched, ["/mnt/nfs"], "the mount itself is free again");
}

#[test]
fn a_walk_that_answers_in_time_ends_the_cool_down_of_its_last_step_and_its_path() {
    let mut p = on_mounts(&["/", "/mnt/nfs"]);
    drop(stuck_walk(&mut p, "/l/a", &["/mnt/nfs/a"], &[]));
    drop(stuck_on(&mut p, "/l/a"));
    assert!(p.settle(WAIT), "the released calls returned");
    assert_eq!(p.cooling(), 2, "the step and the path cool");
    p.advance_clock(COOL_DOWN_START);
    let (r, _) = walk(&mut p, "/l/a", &["/mnt/nfs", "/mnt/nfs/a"]);
    r.expect("the walk answers once the cool-downs pass");
    assert_eq!(p.cooling(), 0);
}

#[test]
fn a_finished_walk_leaves_no_step_behind() {
    let mut p = on_mounts(&["/", "/mnt/nfs"]);
    walk(&mut p, "/l", &["/mnt/nfs/a"]).0.expect("the walk");
    let r: Result<(), _> = p.run_walk("/l", |walk| {
        walk.step("/mnt/nfs/b")?;
        panic!("the walk says no")
    });
    assert!(matches!(r, Err(ProbeError::Panicked(_))), "{r:?}");
    // The same worker's next call names no path: it must not stand where the walks did.
    let gate = stuck_on(&mut p, "/x");
    blocked_on(&p.run("/x", || ()), "/x");
    answers(&mut p, "/mnt/nfs/a");
    answers(&mut p, "/mnt/nfs/b");
    drop(gate);
}

#[test]
fn a_guard_capped_at_two_refuses_the_third() {
    let guard = guard_over(&["/", "/a", "/b", "/c"]).with_max_stuck(2);
    let mut p = Prober::with_guard(TIMEOUT, guard.clone());
    let told = |full: bool| format!("{guard:?}").contains(&format!("told_full: {full}"));
    let a = stuck_walk(&mut p, "/l/a", &["/a/1"], &[]);
    answers(&mut p, "/c/1");
    let b = stuck_walk(&mut p, "/l/b", &["/b/1"], &[]);
    assert_eq!(p.stuck(), 2, "no table read is stuck");
    let (r, touched) = walk(&mut p, "/l/c", &["/c/1"]);
    assert!(matches!(r, Err(ProbeError::Full(2))), "{r:?}");
    assert!(touched.is_empty(), "{touched:?}");
    assert!(!p.settle(MS), "both are still stuck");
    assert!(told(true), "the cap is told once while the guard is full");
    drop(a);
    settle_to(&mut p, 1);
    assert!(told(false), "a later cap is told again");
    walk(&mut p, "/l/c", &["/c/1"]).0.expect("below the cap");
    drop(b);
}

#[test]
fn a_walk_whose_worker_dies_leaves_no_step_behind() {
    let dying = Arc::new(AtomicBool::new(false));
    let on_clock = Arc::clone(&dying);
    // The worker reads the clock after the call, outside what catches the call's panics.
    let guard = ProbeGuard::without_mounts(Arc::new(move || {
        assert!(!on_clock.swap(false, Ordering::SeqCst), "the worker dies");
        Instant::now()
    }));
    let mut p = Prober::with_guard(TIMEOUT, guard.clone());
    let r = p.run_walk("/a", move |walk| {
        walk.step("/a")?;
        dying.store(true, Ordering::SeqCst);
        Ok(())
    });
    assert!(matches!(r, Err(ProbeError::Panicked(_))), "{r:?}");
    let state = format!("{guard:?}");
    assert!(state.contains("walking: 0"), "{state}");
    answers(&mut p, "/a");
}
