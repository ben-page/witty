//! The control socket's server end: checks who connects and serves each connection until the listener stops.
//!
//! One accept thread, and two threads for each connection.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use witty_platform::{Listener, PlatformError, accept, listen_at, peer_is_us, shutdown_listener};

use super::connection::{
    Ancestors, CALL_SLOTS, ControlSink, Limits, Shared, Slots, WAITER_SLOTS, busy, restarting,
    serve, write_reply,
};

/// Connections that have not sent a request yet. After an upgrade every waiter connects at once.
const OPENING_SLOTS: usize = CALL_SLOTS + WAITER_SLOTS;
/// Pause after a failed `accept` (e.g. out of file descriptors).
const ACCEPT_BACKOFF: Duration = Duration::from_millis(50);
/// The longest [`ControlListener::release`] waits for the connections to end.
const STOP_WAIT: Duration = Duration::from_secs(1);
/// The accept thread's name.
const THREAD_NAME: &str = "witty-control";

/// Why the control socket could not be served.
#[derive(Debug, thiserror::Error)]
pub enum ControlListenError {
    /// The socket could not be bound.
    #[error("cannot listen for agents' calls at {path}: {source}")]
    Listen {
        /// The socket path.
        path: PathBuf,
        /// The cause.
        source: PlatformError,
    },
    /// The accept thread could not be started.
    #[error("cannot start thread {THREAD_NAME}: {0}")]
    Thread(#[source] io::Error),
}

/// The listening control socket. Dropping it does what [`release`](Self::release) does.
pub struct ControlListener {
    /// `None` once stopped.
    listener: Option<Arc<Listener>>,
    stop: Arc<AtomicBool>,
    accept: Option<thread::JoinHandle<()>>,
    /// Dropped to end every connection.
    stopping: Option<Sender<()>>,
    /// Disconnects when the accept thread and every connection have ended.
    ended: Receiver<()>,
}

impl ControlListener {
    /// Binds `path` and serves it: every request of a process of this user reaches `sink`. `ancestors` tells which
    /// agent a calling process belongs to.
    ///
    /// # Errors
    /// The socket cannot be bound (another server listens there, or an I/O error), or a thread cannot be started.
    pub fn start(
        path: &Path,
        ancestors: Ancestors,
        sink: Arc<dyn ControlSink>,
    ) -> Result<Self, ControlListenError> {
        Self::start_with(path, ancestors, sink, Limits::default())
    }

    fn start_with(
        path: &Path,
        ancestors: Ancestors,
        sink: Arc<dyn ControlSink>,
        limits: Limits,
    ) -> Result<Self, ControlListenError> {
        let listener = listen_at(path).map_err(|source| ControlListenError::Listen {
            path: path.to_path_buf(),
            source,
        })?;
        let listener = Arc::new(listener);
        let stop = Arc::new(AtomicBool::new(false));
        let (stopping_tx, stopping) = crossbeam_channel::bounded(0);
        let (ended_tx, ended) = crossbeam_channel::bounded(0);
        let shared = Shared {
            ancestors,
            sink,
            limits,
            stop: Arc::clone(&stop),
            stopping,
            calls: Slots::new(CALL_SLOTS),
            waiters: Slots::new(WAITER_SLOTS),
        };
        let on = Arc::clone(&listener);
        let accept = thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || accept_loop(&on, &Arc::new(shared), &ended_tx))
            .map_err(ControlListenError::Thread)?;
        Ok(Self {
            listener: Some(listener),
            stop,
            accept: Some(accept),
            stopping: Some(stopping_tx),
            ended,
        })
    }

    /// Stops serving, for an upgrade: takes no more connections, removes the socket file, writes the replies already
    /// given and closes every connection, so that waiters notice and connect to the next server, which can bind the
    /// path as soon as this returns. A peer whose request was not taken gets a `restarting` error first. One that does
    /// not read its reply is waited for one second at most, and its connection then ends by itself.
    pub fn release(mut self) {
        self.stop_serving();
    }

    fn stop_serving(&mut self) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        self.stop.store(true, Ordering::Release);
        if let Err(e) = shutdown_listener(&listener) {
            tracing::debug!(error = %e, "control listener shutdown");
        }
        // The accept thread wakes at once and drops its handle, so this drop removes the socket file: before any
        // waiter is closed, which would otherwise connect here again.
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
        drop(listener);
        self.stopping = None;
        if self.ended.recv_timeout(STOP_WAIT) == Err(RecvTimeoutError::Timeout) {
            tracing::warn!("a control connection did not end in time; leaving it");
        }
    }
}

impl Drop for ControlListener {
    fn drop(&mut self) {
        self.stop_serving();
    }
}

/// Accepts connections until the listener stops. Every thread it starts holds a copy of `ended`.
fn accept_loop(listener: &Listener, shared: &Arc<Shared>, ended: &Sender<()>) {
    let opening = Slots::new(OPENING_SLOTS);
    loop {
        let conn = accept(listener);
        let stopped = shared.stop.load(Ordering::Acquire);
        let stream = match conn {
            Ok(stream) => stream,
            Err(_) if stopped => break,
            Err(e) => {
                tracing::warn!(error = %e, "control accept failed");
                thread::sleep(ACCEPT_BACKOFF);
                continue;
            }
        };
        if !peer_is_us(&stream) {
            tracing::warn!("refused a control connection from another user");
            continue;
        }
        if stopped {
            // It was queued before the socket was shut down. `accept` fails after the last of those.
            write_reply(&stream, &restarting(), shared.limits.write);
            continue;
        }
        let Some(slot) = opening.take() else {
            // A new connection's buffer is empty, so this does not wait.
            write_reply(&stream, &busy(), shared.limits.write);
            continue;
        };
        let stream = Arc::new(stream);
        let spawned = thread::Builder::new()
            .name("witty-control-read".to_owned())
            .spawn({
                let (stream, shared, ended) =
                    (Arc::clone(&stream), Arc::clone(shared), ended.clone());
                move || {
                    let _ended = ended;
                    serve(&stream, slot, &shared);
                    // Before `_ended`: once the listener has stopped, the connection is closed and the sink let go of.
                    drop((stream, shared));
                }
            });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "no thread for a control connection");
            write_reply(&stream, &busy(), shared.limits.write);
        }
    }
}

#[cfg(test)]
mod tests;
