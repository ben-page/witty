//! Running the server: [`run`] and [`run_with_shutdown`] start the router and
//! the accept loop and wait for the router to end.

use std::sync::Arc;
use std::thread;

use crossbeam_channel::Receiver;
use jetty_platform::{Listener, shutdown_listener};

use crate::latency::KeyStamps;
use crate::listener;
use crate::router::{self, Router, RouterEnd};
use crate::{ServerConfig, ServerError};

/// How a server that returned without an error ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use = "a server handed over must exit at once"]
pub enum Served {
    /// It stopped: its terminals ended, its windows closed and its state saved, as usual.
    Stopped,
    /// It handed itself to a newer build's server (ADR-0037): the windows were told to relaunch, the listeners
    /// released with their socket files kept, and nothing ended or saved. The caller exits at once with success,
    /// before anything else of the server drops or runs: the terminals, the locks and the socket files are the new
    /// server's now (a dropped terminal would end its program).
    HandedOver,
}

/// Serves clients on `listener` until the model says the server may exit (no
/// live terminals and no clients, after at least one client attached), or
/// until no client has reached it within `NO_CLIENT_EXIT` (its launch gave
/// up or died) while it holds no terminals.
///
/// Once the router decides to exit, and before it closes any window, no
/// window is welcomed any more, the accept loop is stopped and the listener
/// is dropped (removing its socket file), so a new server can start on the
/// same path while this one finishes. If the accept loop cannot be stopped,
/// its thread is left running and the listener is kept open, its file left
/// for the next `listen_at` to replace. Then every window is closed, the
/// last save of Recently closed is waited for (at most [`STORE_WAIT`](crate::STORE_WAIT)) and
/// remaining terminals are told to end. Every wait on the way is bounded.
///
/// # Errors
/// [`ServerError::Thread`] if the accept or router thread cannot start;
/// [`ServerError::RouterPanicked`] if the router panics with no terminal to
/// blame (a panic blamed on a terminal ends only that terminal); everything
/// is ended first, as on `shutdown`. When a keeper keeps the terminals
/// ([`TerminalKeeper::keeps`](crate::TerminalKeeper::keeps)), such a panic
/// ends none: [`ServerError::TerminalsLeftToKeeper`], and the caller exits at
/// once.
///
/// A server the keeper asks to hand itself to a newer build (ADR-0037) returns [`Served::HandedOver`] once it has;
/// otherwise [`Served::Stopped`].
pub fn run(listener: Listener, cfg: ServerConfig) -> Result<Served, ServerError> {
    run_with_shutdown(listener, cfg, crossbeam_channel::never())
}

/// Like [`run`], and a message on `shutdown` (the composition root sends one
/// on `SIGTERM`) ends everything for a restart: the terminals' folders are
/// noted, the workspace layouts are saved for the next server to restore
/// (ADR-0034), every terminal ends without a Recently closed record, every
/// window is told `WindowClosed`, and the server returns. A disconnected
/// `shutdown` is ignored.
///
/// # Errors
/// As [`run`].
pub fn run_with_shutdown(
    listener: Listener,
    cfg: ServerConfig,
    shutdown: Receiver<()>,
) -> Result<Served, ServerError> {
    run_inner(listener, cfg, shutdown, shutdown_listener)
}

/// [`run_with_shutdown`], with the call that stops the accept loop given: a test
/// injects its failure.
fn run_inner(
    listener: Listener,
    cfg: ServerConfig,
    shutdown: Receiver<()>,
    stop_accepting: listener::ShutdownListener,
) -> Result<Served, ServerError> {
    let waits = cfg.exit_waits;
    let now = router::Moment::read();
    let epoch = now.at;
    let queue_budget = cfg.queue_budget;
    let latency = Arc::new(KeyStamps::new(cfg.latency_trace));
    let tx = cfg.inbox.sender();
    // Built before the accept thread so a failed writer spawn leaks nothing.
    let state = Router::new(cfg, now, shutdown, Arc::clone(&latency))?;
    // The router stops it once it decides to exit; dropped with the router
    // if that thread never starts.
    let listening = listener::Listening::start(
        listener,
        tx,
        epoch,
        queue_budget,
        latency,
        stop_accepting,
        waits.handshake,
    )
    .map_err(|source| ServerError::Thread {
        what: "accept",
        source,
    })?;
    thread::Builder::new()
        .name("jetty-router".into())
        .spawn(move || state.run(listening))
        .map_err(|source| ServerError::Thread {
            what: "router",
            source,
        })
        .and_then(|h| match h.join() {
            Ok(RouterEnd::Clean) => Ok(Served::Stopped),
            Ok(RouterEnd::HandedOver) => Ok(Served::HandedOver),
            // Ended after a panic no terminal could be blamed for, or a
            // panic escaped the router's own containment.
            Ok(RouterEnd::Panicked) | Err(_) => Err(ServerError::RouterPanicked),
            Ok(RouterEnd::LeftToKeeper) => Err(ServerError::TerminalsLeftToKeeper),
        })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use crate::router::test_support::LIVENESS;

    fn refuse_shutdown(_listener: &Listener) -> std::io::Result<()> {
        Err(std::io::Error::other(
            "injected: the listener cannot be shut down",
        ))
    }

    /// The accept loop cannot be woken: the server still returns, without
    /// joining the accept thread (still blocked in `accept`).
    #[test]
    fn the_server_returns_when_the_listener_cannot_be_stopped() {
        let dir = tempfile::tempdir().expect("dir");
        let listener = jetty_platform::listen_at(&dir.path().join("s.sock")).expect("listen");
        let (shutdown_tx, shutdown) = crossbeam_channel::bounded(1);
        let (done_tx, done) = crossbeam_channel::bounded(1);
        thread::spawn(move || {
            let cfg = router::test_support::config();
            let r = run_inner(listener, cfg, shutdown, refuse_shutdown);
            let _ = done_tx.send(r);
        });
        shutdown_tx.send(()).expect("signal shutdown");
        let r = done
            .recv_timeout(LIVENESS)
            .expect("the server returned although its listener could not be stopped");
        assert!(r.is_ok(), "{r:?}");
    }
}
