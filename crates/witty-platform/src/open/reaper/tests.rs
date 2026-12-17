//! The reaper, with real processes: what it reports, what it drops, a program that cannot start, and a wait that blocks.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError};

use super::super::OPENER_FAILURE_WINDOW;
use super::super::xdg::xdg_open_failure;
use super::*;

/// How long a test waits for a report: the opener exits at once, so only a slow machine nears it.
const WAIT: Duration = Duration::from_secs(10);

/// A callback that hands its text to the returned channel; the channel ends when the callback is dropped uncalled.
fn reported() -> (OnOpenerFailure, Receiver<String>) {
    let (tx, rx) = mpsc::channel();
    (
        Box::new(move |text| {
            let _ = tx.send(text);
        }),
        rx,
    )
}

/// `sh -c "$script"`.
fn sh(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    command
}

#[test]
fn a_failing_opener_is_reported() {
    let (failed, rx) = reported();
    spawn_reaped(
        sh("exit 4"),
        "test-reaper",
        xdg_open_failure,
        OPENER_FAILURE_WINDOW,
        failed,
    )
    .expect("sh starts");
    assert_eq!(
        rx.recv_timeout(WAIT),
        Ok("the desktop could not open it (exit status 4)".to_owned())
    );
}

#[test]
fn a_succeeding_opener_is_never_reported() {
    let (failed, rx) = reported();
    spawn_reaped(
        Command::new("true"),
        "test-reaper",
        xdg_open_failure,
        OPENER_FAILURE_WINDOW,
        failed,
    )
    .expect("true starts");
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

#[test]
fn a_failure_after_the_window_is_not_reported() {
    let (failed, rx) = reported();
    spawn_reaped(
        sh("exit 4"),
        "test-reaper",
        xdg_open_failure,
        Duration::ZERO,
        failed,
    )
    .expect("sh starts");
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

#[test]
fn a_program_that_cannot_start_is_an_error_at_once() {
    let (failed, rx) = reported();
    let err = spawn_reaped(
        Command::new("/nonexistent/witty-x"),
        "test-reaper",
        xdg_open_failure,
        OPENER_FAILURE_WINDOW,
        failed,
    )
    .expect_err("nothing to start");
    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    assert_eq!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected));
}

#[test]
fn a_wait_that_does_not_return_does_not_hold_its_caller() {
    let (open, gate) = crossbeam_channel::bounded::<()>(0);
    let (done_tx, done) = crossbeam_channel::bounded(1);
    // The caller is a thread, so a helper that waits fails the test instead of hanging it.
    let (returned_tx, returned) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        reap_apart(move || {
            let _ = gate.recv();
            let _ = done_tx.send(std::thread::current().name().map(str::to_owned));
        });
        let _ = returned_tx.send(());
    });
    let wait = Duration::from_secs(10);
    returned
        .recv_timeout(wait)
        .expect("the caller went on while the wait blocked");
    assert!(done.is_empty(), "the wait still blocks");
    drop(open);
    let name = done.recv_timeout(wait).expect("the wait ran to its end");
    assert_eq!(name.as_deref(), Some("witty-reap"));
}
