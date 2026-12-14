use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use jetty_platform::Signal;

use super::*;

/// Long enough that a missing end is a bug, not a slow machine.
const WAIT: Duration = Duration::from_secs(5);

/// A `sleep` child for `secs` seconds, and a handle on it.
fn sleeper(secs: &str) -> (Child, ProcessHandle) {
    let child = Command::new("sleep")
        .arg(secs)
        .spawn()
        .expect("spawn sleep");
    let pidfd = ProcessHandle::open(child.id()).expect("pidfd");
    (child, pidfd)
}

fn proc_dir(child: &Child) -> PathBuf {
    PathBuf::from(format!("/proc/{}", child.id()))
}

#[test]
fn the_constants() {
    assert_eq!(REAP_WAIT, Duration::from_millis(100));
    assert_eq!(MAX_UNREAPED, 16);
}

#[test]
fn a_child_that_has_not_exited_is_reaped_off_the_caller() {
    let (child, pidfd) = sleeper("30");
    let proc_dir = proc_dir(&child);
    let mut r = Reaper::new();
    let start = Instant::now();
    r.reap(child, Some(&pidfd), Duration::from_millis(10));
    let took = start.elapsed();
    assert!(took < Duration::from_secs(1), "the reap waited: {took:?}");
    assert_eq!(r.waiting(), 1, "a reaper thread waits for it");
    pidfd.send_signal(Signal::Kill).expect("kill sleep");
    assert!(
        r.settle(WAIT),
        "the reaper thread ends once the child exits"
    );
    assert!(
        !proc_dir.exists(),
        "{} is left a zombie",
        proc_dir.display()
    );
}

#[test]
fn an_exited_child_is_reaped_inline() {
    let child = Command::new("true").spawn().expect("spawn true");
    let pidfd = ProcessHandle::open(child.id()).expect("pidfd");
    let proc_dir = proc_dir(&child);
    let mut r = Reaper::new();
    r.reap(child, Some(&pidfd), WAIT);
    assert_eq!(r.waiting(), 0, "no thread for a child that exited");
    assert!(
        !proc_dir.exists(),
        "{} is left a zombie",
        proc_dir.display()
    );
}

#[test]
fn without_a_pidfd_the_reap_goes_to_a_thread() {
    let child = Command::new("true").spawn().expect("spawn true");
    let proc_dir = proc_dir(&child);
    let mut r = Reaper::new();
    r.reap(child, None, WAIT);
    assert_eq!(r.waiting(), 1, "no pidfd: a reaper thread");
    assert!(r.settle(WAIT));
    assert!(
        !proc_dir.exists(),
        "{} is left a zombie",
        proc_dir.display()
    );
}

#[test]
fn at_the_cap_the_reaper_is_full() {
    let mut r = Reaper::new();
    let handles: Vec<ProcessHandle> = (0..MAX_UNREAPED)
        .map(|i| {
            assert!(!r.full(), "full at {i}");
            let (child, pidfd) = sleeper("30");
            r.reap(child, Some(&pidfd), Duration::ZERO);
            pidfd
        })
        .collect();
    assert_eq!(r.waiting(), MAX_UNREAPED);
    assert!(r.full(), "full at the cap");
    assert!(r.full(), "still full");
    for h in &handles {
        h.send_signal(Signal::Kill).expect("kill sleep");
    }
    assert!(
        r.settle(WAIT),
        "the reaper threads end once their children die"
    );
    assert!(!r.full(), "below the cap again");
}

#[test]
fn a_dropped_spawn_kills_and_reaps_its_child() {
    let child = Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn sleep");
    let proc_dir = proc_dir(&child);
    let start = Instant::now();
    drop(Spawned::new(child));
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "the drop waited for the child"
    );
    let deadline = Instant::now() + WAIT;
    while proc_dir.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        !proc_dir.exists(),
        "{} was not killed and reaped",
        proc_dir.display()
    );
}

#[test]
fn a_taken_spawn_leaves_its_child_alone() {
    let (child, pidfd) = sleeper("30");
    let mut spawned = Spawned::new(child);
    let mut child = spawned.take().expect("the child");
    drop(spawned);
    assert!(
        !pidfd.wait_exit(Duration::from_millis(200)).expect("poll"),
        "the child was killed after it was taken"
    );
    child.kill().expect("kill");
    child.wait().expect("wait");
}
