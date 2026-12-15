//! What opening a window costs the window's UI thread (`spawn/*`).
//!
//! - `window`: one launch as the client's `OpenWindow` runs it (`apps/client/src/window_launch.rs`'s `open_window`,
//!   called from `logic_frame`): `launch::own_binary`'s lookup of the running executable (a stat), the command
//!   (`launch::command`: the target's arguments and an activation token in the environment) and
//!   `launch::spawn_reaped`, which returns once the child has started and leaves a thread waiting for it. The target
//!   is a new workspace that starts in a terminal's folder (New Window). The child is a stub, not the client: a
//!   shell script that exits at once, which the setup writes into a temp dir as `jetty`. The bench's own executable
//!   is what `own_binary` finds; the stub is what is started.
//!
//! The setup and the wait for each child run outside the timed region: after each launch the bench waits, untimed,
//! until the waiting thread has reaped the child (every `/proc/self/task/*/children` is empty again: the waiting
//! thread spawns the child, so it is that thread's), so no zombie or running stub carries over to the next
//! iteration; one not reaped within 10 s fails the bench. The temp dir is removed at the end. A bench that cannot
//! write the stub or read `/proc/self/task` (not Linux) fails, naming it.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use criterion::{Criterion, criterion_group, criterion_main};
use jetty_platform::ActivationToken;
use jetty_platform::launch::{self, LaunchTarget};

/// How long a child may take to exit and be reaped before the bench fails.
const REAP_DEADLINE: Duration = Duration::from_secs(10);

/// The pids of this process's children that are not yet reaped (running or zombie), whichever thread spawned them.
/// A thread that ended between the listing and the read has none.
fn unreaped_children() -> String {
    fs::read_dir("/proc/self/task")
        .expect("spawn bench: reading /proc/self/task (Linux)")
        .map(|task| {
            let task = task.expect("spawn bench: listing /proc/self/task").path();
            match fs::read_to_string(task.join("children")) {
                Ok(pids) => pids,
                Err(_) if !task.exists() => String::new(),
                Err(e) => panic!(
                    "spawn bench: reading {}/children (CONFIG_PROC_CHILDREN): {e}",
                    task.display()
                ),
            }
        })
        .collect()
}

/// Waits, untimed, until every child of this process has been reaped; fails the bench after [`REAP_DEADLINE`].
fn wait_reaped() {
    let start = Instant::now();
    loop {
        let left = unreaped_children();
        if left.trim().is_empty() {
            return;
        }
        assert!(
            start.elapsed() < REAP_DEADLINE,
            "spawn bench: children {} not reaped after {REAP_DEADLINE:?}",
            left.trim()
        );
        thread::sleep(Duration::from_micros(50));
    }
}

/// Writes the stub program into `dir` as the client program's name: a shell script that exits at once.
fn write_stub(dir: &Path) -> PathBuf {
    let stub = dir.join(launch::CLIENT_PROGRAM);
    fs::write(&stub, "#!/bin/sh\nexit 0\n").expect("spawn bench: writing the stub program");
    make_executable(&stub);
    stub
}

#[cfg(unix)]
fn make_executable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        .expect("spawn bench: making the stub program executable");
}

#[cfg(not(unix))]
fn make_executable(_: &Path) {
    panic!("spawn bench: the stub program is a shell script, which needs a Unix /bin/sh");
}

fn spawn(c: &mut Criterion) {
    assert!(
        unreaped_children().trim().is_empty(),
        "spawn bench: this process has children before the first launch"
    );
    let dir = tempfile::tempdir().expect("spawn bench: creating a temp dir for the stub program");
    let stub = write_stub(dir.path());
    let target = LaunchTarget::NewWorkspace {
        cwd_from: Some(7),
        profile: None,
        name: None,
    };
    let token =
        ActivationToken::new("8a3c1f0e-5b7d-4e2a-9c6f-1d0b2e4a6c8e").expect("a valid token");

    let mut group = c.benchmark_group("spawn");
    group.bench_function("window", |b| {
        b.iter_custom(|iters| {
            let mut timed = Duration::ZERO;
            for _ in 0..iters {
                let start = Instant::now();
                let exe = launch::own_binary(launch::CLIENT_PROGRAM);
                black_box(&exe);
                launch::spawn_reaped(
                    launch::command(&stub, &target, Some(&token)),
                    "jetty-window-wait",
                )
                .expect("spawn bench: starting the stub program");
                drop(exe);
                timed += start.elapsed();
                wait_reaped();
            }
            timed
        });
    });
    group.finish();

    wait_reaped();
    dir.close()
        .expect("spawn bench: removing the stub's temp dir");
}

criterion_group!(benches, spawn);
criterion_main!(benches);
