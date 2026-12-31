//! The server's locks: the server lock, waited for while another server finishes, and the state folder's lock; and the
//! wait of an upgrade's new server for both, and for the sockets ([`while_held`]).

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Context;
use witty_platform::{PlatformError, StateLock, connect_at};
#[cfg(target_os = "linux")]
use witty_platform::{ProcessHandle, peer_pid};
use witty_server::STORE_WAIT;

/// How long a server started while another finishes waits for the server
/// lock: the finishing server's store wait, plus a margin for its closing
/// windows' grace (2 s) and the rest of its exit. An upgrade's new server that
/// binds for itself waits as long for its locks and sockets together.
pub(crate) const LOCK_WAIT: Duration = STORE_WAIT.saturating_add(Duration::from_secs(5));
/// The first pause before the server lock is tried again; it doubles after
/// each try, up to [`LOCK_BACKOFF_MAX`].
const LOCK_BACKOFF: Duration = Duration::from_millis(20);
/// The longest pause between tries of the server lock.
const LOCK_BACKOFF_MAX: Duration = Duration::from_millis(500);
/// The pause between tries in [`while_held`]: a child between its `fork` and its `exec` lets go within milliseconds.
const HELD_RETRY: Duration = Duration::from_millis(20);

/// Sleeps `d`, cut short at `deadline`; `false` once `deadline` has passed.
pub(crate) fn pause_until(deadline: Instant, d: Duration) -> bool {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return false;
    }
    std::thread::sleep(d.min(left));
    true
}

/// Whether a server that still runs answers on `socket`.
///
/// Connecting is not enough. A server that was killed while it started a program leaves that program's process copies
/// of its socket and its locks until its `exec` closes them (close-on-exec), and a connection to such a socket
/// succeeds though nobody will accept it. The kernel names the process that listens, so that one is looked at too.
pub(crate) fn server_runs(socket: &Path) -> bool {
    let Ok(stream) = connect_at(socket) else {
        return false;
    };
    // A process that cannot be told counts as running: this server then steps aside, as for any that answers.
    #[cfg(target_os = "linux")]
    if let Some(pid) = peer_pid(&stream) {
        return match ProcessHandle::open(pid) {
            Ok(server) => !server.has_exited(),
            Err(_) => Path::new("/proc").join(pid.to_string()).exists(),
        };
    }
    drop(stream);
    true
}

/// Takes the server lock with `lock`. While another process holds it: if a
/// server `answers` on the socket, it is running, and `None` is returned at
/// once; if none answers, a server is finishing (it stops listening first and
/// lets go of the lock last) or was killed ([`server_runs`]), so the lock is tried again after a `pause`
/// that starts at [`LOCK_BACKOFF`] and doubles up to [`LOCK_BACKOFF_MAX`],
/// until `pause` says the wait is over (`None`).
///
/// # Errors
/// Any failure of `lock` other than [`PlatformError::AlreadyRunning`].
pub(crate) fn take_lock<L>(
    mut lock: impl FnMut() -> Result<L, PlatformError>,
    mut answers: impl FnMut() -> bool,
    mut pause: impl FnMut(Duration) -> bool,
) -> Result<Option<L>, PlatformError> {
    let mut backoff = LOCK_BACKOFF;
    let mut said = false;
    loop {
        match lock() {
            Ok(l) => return Ok(Some(l)),
            Err(PlatformError::AlreadyRunning { .. }) => {}
            Err(e) => return Err(e),
        }
        if answers() {
            tracing::info!("a server is already running; exiting");
            return Ok(None);
        }
        if !std::mem::replace(&mut said, true) {
            tracing::info!("a server is finishing; waiting for its lock");
        }
        if !pause(backoff) {
            tracing::warn!(wait = ?LOCK_WAIT, "the finishing server kept its lock; exiting");
            return Ok(None);
        }
        backoff = backoff.saturating_mul(2).min(LOCK_BACKOFF_MAX);
    }
}

/// Takes a lock or binds a socket with `take`, trying again after a `pause` of [`HELD_RETRY`] while another process
/// holds it, until `pause` says the time is up. It is tried at least once.
///
/// # Errors
/// The last failure of `take`: [`PlatformError::AlreadyRunning`] or [`PlatformError::StateInUse`] when it was still
/// held at the end, any other at once.
pub(crate) fn while_held<T>(
    mut take: impl FnMut() -> Result<T, PlatformError>,
    pause: &mut impl FnMut(Duration) -> bool,
) -> Result<T, PlatformError> {
    let mut said = false;
    loop {
        match take() {
            Err(e @ (PlatformError::AlreadyRunning { .. } | PlatformError::StateInUse { .. })) => {
                if !std::mem::replace(&mut said, true) {
                    tracing::info!(held = %e, "waiting for the older server to let go of it");
                }
                if !pause(HELD_RETRY) {
                    return Err(e);
                }
            }
            other => return other,
        }
    }
}

/// The state folder's lock as `locked` gave it, or `None` to run without it.
///
/// # Errors
/// Another server holds it: this server refuses to start. Any other failure is logged and the
/// server runs without the lock, as its stores could not write to such a folder either.
pub(crate) fn state_lock_or_without(
    locked: Result<StateLock, PlatformError>,
) -> anyhow::Result<Option<StateLock>> {
    match locked {
        Ok(lock) => Ok(Some(lock)),
        Err(e @ PlatformError::StateInUse { .. }) => {
            tracing::error!(error = %e, "refusing to start");
            Err(e).context("refusing to start")
        }
        Err(e) => {
            tracing::warn!(error = %e, "running without the state folder's lock");
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests;
