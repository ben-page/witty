//! The keeper's start: it closes what its starter left open, and a second keeper waits for the first's lock before
//! it gives up.
//!
//! Each keeper runs with `XDG_RUNTIME_DIR`, `XDG_STATE_HOME` and `HOME` in temp dirs, so it can never reach a
//! keeper or server the user is running; the test signals only the children it spawned.
#![allow(clippy::expect_used, clippy::unwrap_used)]

// Shared with `tests/keeper.rs`, which uses the rest of it.
#[allow(dead_code)]
mod support;

use support::*;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use jetty_platform::{FileLock, lock_file, runtime_dir_in, text_memfd};
use jetty_protocol::keeper::Role;

/// How long a keeper waits for `keeper.lock` before it leaves the keeper holding it running: 2 s (the keeper's
/// `KEEPER_LOCK_WAIT`).
const KEEPER_LOCK_WAIT: Duration = Duration::from_secs(2);

/// How `/proc/<pid>/fd/<n>` names the file [`text_memfd`] makes.
const TEXT_MEMFD_LINK: &str = "/memfd:jetty-text (deleted)";

/// The targets of process `pid`'s descriptors, read from `/proc/<pid>/fd`. A descriptor that closes while it is read
/// is left out.
fn fd_links(pid: u32) -> Vec<PathBuf> {
    std::fs::read_dir(format!("/proc/{pid}/fd"))
        .expect("read the keeper's descriptors")
        .filter_map(|entry| std::fs::read_link(entry.ok()?.path()).ok())
        .collect()
}

/// The keeper's lock in `sandbox`, its folder made as a keeper makes it.
fn lock_path(sandbox: &Sandbox) -> PathBuf {
    runtime_dir_in(&sandbox.runtime)
        .expect("the runtime folder")
        .join("keeper.lock")
}

/// Takes the keeper's lock in `sandbox`, as a running keeper holds it.
fn hold_lock(sandbox: &Sandbox) -> FileLock {
    lock_file(&lock_path(sandbox), Duration::ZERO).expect("take keeper.lock")
}

/// Waits until `keeper` has `lock` open (it is waiting for it), failing after [`LIVENESS`] or if it exits first.
fn wait_for_lock_open(keeper: &mut ChildGuard, lock: &std::path::Path, sandbox: &Sandbox) {
    let lock = std::fs::canonicalize(lock).expect("canonical lock path");
    let deadline = Instant::now() + LIVENESS;
    while !fd_links(keeper.0.id()).contains(&lock) {
        if let Some(status) = keeper.0.try_wait().expect("try_wait") {
            panic!(
                "the keeper exited ({status}) before it opened its lock; {}",
                sandbox.log()
            );
        }
        assert!(
            Instant::now() < deadline,
            "the keeper never opened its lock"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A descriptor its starter left open across `exec` (here, a memory file without close-on-exec) is closed before
/// the keeper listens: the long-lived keeper would otherwise hold it, and pass it to every server, for its life.
#[test]
fn a_keeper_closes_the_descriptors_its_starter_left_open() {
    let sandbox = Sandbox::new();
    let leaked = text_memfd(b"left open").expect("an inheritable memory file");
    assert!(
        fd_links(std::process::id()).contains(&PathBuf::from(TEXT_MEMFD_LINK)),
        "the test does not hold the memory file it leaks"
    );
    let keeper = sandbox.running_keeper();
    let links = fd_links(keeper.0.id());
    assert!(
        !links.contains(&PathBuf::from(TEXT_MEMFD_LINK)),
        "the keeper holds its starter's descriptor: {links:?}; {}",
        sandbox.log()
    );
    drop(leaked);
}

/// A keeper finding the lock held waits for it (a keeper on its way out lets go within the wait), then leaves the
/// holder be and exits 0.
#[test]
fn a_second_keeper_waits_for_the_lock_then_exits() {
    let sandbox = Sandbox::new();
    let _lock = hold_lock(&sandbox);
    let started = Instant::now();
    let mut keeper = sandbox.keeper();
    let status = exit_of(&mut keeper, "the second keeper");
    assert!(status.success(), "exited with {status}; {}", sandbox.log());
    assert!(
        started.elapsed() >= KEEPER_LOCK_WAIT / 2,
        "exited after {:?}, before its wait",
        started.elapsed()
    );
    assert!(!sandbox.socket().exists(), "the second keeper listened");
}

/// A keeper started while another holds the lock runs once the lock is let go within its wait.
#[test]
fn a_keeper_started_as_the_lock_frees_runs() {
    let sandbox = Sandbox::new();
    let lock = hold_lock(&sandbox);
    let mut keeper = sandbox.keeper();
    wait_for_lock_open(&mut keeper, &lock_path(&sandbox), &sandbox);
    drop(lock);
    sandbox.wait_listening(&mut keeper);
    let (_s, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME, "{}", sandbox.log());
}

/// A second keeper started beside a running one waits out its lock, exits 0, and leaves the first running.
#[test]
fn a_second_keeper_leaves_the_first_running() {
    let sandbox = Sandbox::new();
    let mut first = sandbox.running_keeper();
    let started = Instant::now();
    let mut second = sandbox.keeper();
    let status = exit_of(&mut second, "the second keeper");
    assert!(status.success(), "exited with {status}; {}", sandbox.log());
    assert!(
        started.elapsed() >= KEEPER_LOCK_WAIT / 2,
        "exited after {:?}, before its wait",
        started.elapsed()
    );
    assert!(
        first.0.try_wait().expect("try_wait").is_none(),
        "the first keeper stopped"
    );
    let (_s, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME, "the first keeper still answers");
}
