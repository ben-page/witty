//! Spawning a program with its stdio closed, reaping it on a thread of its own, and reporting a failure soon after
//! its start ([`OnOpenerFailure`]); and reaping a killed child without waiting for it ([`reap_apart`]).

use std::io;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::OnOpenerFailure;

/// Runs `command` with stdio null on the new thread `thread`, which spawns it, waits for it and calls
/// `failed(describe(status)?)` when it exits within `window` of its start; a later failure is logged at `debug`, and
/// `failed` is dropped uncalled otherwise.
///
/// The thread starts first and spawns the child itself: a thread that cannot start leaves no child behind, so none
/// is ever left a zombie. The caller waits only for the spawn's answer.
///
/// # Errors
/// The spawn's error; the thread's own when it cannot start, or "the opener's thread stopped" when it ended without
/// answering.
pub(super) fn spawn_reaped(
    mut command: Command,
    thread: &str,
    describe: impl Fn(ExitStatus) -> Option<String> + Send + 'static,
    window: Duration,
    failed: OnOpenerFailure,
) -> io::Result<()> {
    let (spawned_tx, spawned) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name(thread.to_owned())
        .spawn(move || {
            let child = command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            let started = Instant::now();
            let mut child = match child {
                Ok(child) => {
                    let _ = spawned_tx.send(Ok(()));
                    child
                }
                Err(e) => {
                    let _ = spawned_tx.send(Err(e));
                    return;
                }
            };
            match child.wait() {
                Ok(status) => {
                    let Some(text) = describe(status) else {
                        return;
                    };
                    let after = started.elapsed();
                    if after < window {
                        failed(text);
                    } else {
                        tracing::debug!(
                            ?after,
                            error = text,
                            "an opener failed after the window to report it"
                        );
                    }
                }
                Err(e) => tracing::debug!(error = %e, "an opener could not be waited for"),
            }
        })?;
    spawned
        .recv()
        .unwrap_or_else(|_| Err(io::Error::other("the opener's thread stopped")))
}

/// Runs `wait`, the wait for a killed child, on a short-lived thread, and returns at once. With no thread to be had the
/// child is not waited for, and stays a zombie until this process ends (logged).
///
/// The threads need no cap: each stands for a process that is stuck anyway, and few get stuck, since a window refuses
/// the files on a stuck mount before it runs `xdg-mime` on one.
pub(super) fn reap_apart(wait: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("jetty-reap".to_owned())
        .spawn(wait);
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "a killed helper could not be reaped");
    }
}

/// Why the program `program` (its file name) failed, by `status`; `None` for success.
pub(super) fn program_failure(program: &str, status: ExitStatus) -> Option<String> {
    use std::os::unix::process::ExitStatusExt;
    match (status.code(), status.signal()) {
        (Some(0), _) | (None, None) => None,
        (Some(n), _) => Some(format!("{program} exited with status {n}")),
        (None, Some(signal)) => Some(format!("{program} was stopped by signal {signal}")),
    }
}

#[cfg(test)]
mod tests;
