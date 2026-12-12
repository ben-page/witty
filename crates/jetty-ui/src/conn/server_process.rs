//! The server's process, pinned when the socket is connected, and how it is
//! stopped (`SIGTERM`, then `SIGKILL`) when it is an older, incompatible one.

use std::io;
use std::time::Duration;

use jetty_platform::{ProcessHandle, Signal, Stream, peer_pid, process_name};

/// Why [`Connection::stop_server`](super::Connection::stop_server) did not
/// stop the server.
#[derive(Debug, thiserror::Error)]
pub enum StopError {
    /// The process serving the socket is not named `jetty-server`; it is
    /// never signalled.
    #[error("the socket is not served by jetty-server")]
    NotOurServer,
    /// This connection has no handle on the server's process (another
    /// transport, or the process could not be identified at connect).
    #[error("this connection cannot stop its server")]
    Unsupported,
    /// The server was still running after `SIGTERM`, then `SIGKILL`.
    #[error("the server is still running after SIGKILL")]
    StillRunning,
    /// Signalling or waiting failed.
    #[error("{0}")]
    Io(io::Error),
}

impl From<io::Error> for StopError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// How long [`Connection::stop_server`](super::Connection::stop_server) gives the server to end after
/// `SIGTERM` before it sends `SIGKILL` (ADR-0015).
pub(crate) const STOP_GRACE: Duration = Duration::from_secs(5);
/// How long to wait for the process to go after `SIGKILL`.
const KILL_WAIT: Duration = Duration::from_secs(1);
/// The server's process name, as `/proc/<pid>/comm` shows it.
pub(super) const SERVER_NAME: &str = "jetty-server";

/// The server's process: its pid (to read its name) and a pidfd (to signal
/// it), opened together right after the connect. It outlives the socket's
/// end, so an incompatible server can be stopped after it hung up.
pub(crate) struct ServerProcess {
    pub(super) pid: u32,
    pub(super) pidfd: ProcessHandle,
}

impl ServerProcess {
    pub(super) fn open(pid: u32) -> io::Result<Self> {
        Ok(Self {
            pid,
            pidfd: ProcessHandle::open(pid)?,
        })
    }

    /// Pins the process serving `stream`, from the socket's peer
    /// credentials, so it can be stopped later without risk of hitting a
    /// recycled pid. Call it right after the connect. `None`, said in the
    /// log, when it cannot be identified: that server cannot be restarted
    /// from here.
    pub(crate) fn serving(stream: &Stream) -> Option<Self> {
        match peer_pid(stream).map(Self::open) {
            Some(Ok(p)) => Some(p),
            Some(Err(e)) => {
                tracing::warn!(error = %e, "cannot pin the server's process; it cannot be restarted from here");
                None
            }
            None => {
                tracing::warn!(
                    "the socket names no server process; it cannot be restarted from here"
                );
                None
            }
        }
    }

    /// Stops the server: see [`stop_process`].
    ///
    /// # Errors
    /// See [`StopError`].
    pub(super) fn stop(&self, grace: Duration) -> Result<(), StopError> {
        stop_process(self, SERVER_NAME, grace)
    }
}

/// Stops `p` if it is named `expected`: `SIGTERM`, up to `grace` to exit,
/// then `SIGKILL` and up to [`KILL_WAIT`]. Signals go through the pidfd, so
/// they never reach a process that reused the pid; a process already gone
/// counts as stopped.
pub(super) fn stop_process(
    p: &ServerProcess,
    expected: &str,
    grace: Duration,
) -> Result<(), StopError> {
    if p.pidfd.has_exited() {
        return Ok(());
    }
    if process_name(p.pid).as_deref() != Some(expected) {
        // The name was unreadable or another's: gone just now (the pid may
        // even name another process by now), or not the server. Nothing is
        // signalled either way.
        return if p.pidfd.has_exited() {
            Ok(())
        } else {
            Err(StopError::NotOurServer)
        };
    }
    tracing::info!(pid = p.pid, "stopping the server: SIGTERM");
    p.pidfd.send_signal(Signal::Term)?;
    if p.pidfd.wait_exit(grace)? {
        return Ok(());
    }
    tracing::warn!(pid = p.pid, "the server ignored SIGTERM; sending SIGKILL");
    p.pidfd.send_signal(Signal::Kill)?;
    if p.pidfd.wait_exit(KILL_WAIT)? {
        Ok(())
    } else {
        Err(StopError::StillRunning)
    }
}
