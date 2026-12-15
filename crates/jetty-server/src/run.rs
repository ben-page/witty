//! Running the server: [`run`] and [`run_with_shutdown`] start the router and
//! the accept loop and wait for the router to end.

use std::sync::Arc;
use std::thread;

use crossbeam_channel::Receiver;
use jetty_platform::{Listener, shutdown_listener};

use crate::latency::KeyStamps;
use crate::listener::{self, ListenPlan};
use crate::router::{self, Router, RouterEnd};
use crate::{ServerConfig, ServerError, Upgrade};

/// How a server that returned without an error ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use = "a server handed over must exit at once"]
pub enum Served {
    /// It stopped: its terminals ended, its windows closed and its state saved, as usual.
    Stopped,
    /// It handed itself to a newer build's server (ADR-0037): the windows were told to relaunch, the listeners
    /// released with their socket files kept, and nothing ended or saved. The caller exits at once with
    /// [`SERVER_HANDED_OVER`](jetty_protocol::keeper::SERVER_HANDED_OVER), which tells the keeper so, before anything
    /// else of the server drops or runs: the terminals, the locks and the socket files are the new server's now (a
    /// dropped terminal would end its program).
    HandedOver,
    /// It was an upgrade's new server ([`take_over`]) and did not take over. Before `Ready` the older server was
    /// told and serves on. After `Ready` it exits all the same: the keeper, told here (`TakeOverResult`), gives the
    /// terminals back to it while it runs and restarts its start command once it exits; if it had exited already,
    /// they stay with this server and the keeper restarts this server's command, which starts plain. Either way
    /// the programs survive and their screens do not. Nothing was ended or saved here. The caller exits at once
    /// with a failure, before anything else of the server drops or runs (a dropped terminal would end its program).
    Aborted,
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
    spawn_router(move || state.run(listening))
}

/// Takes over from an older build's server (ADR-0037, "The handoff"), as `upgrade` says, then serves as
/// [`run_with_shutdown`] does. Before the older server says `Released`, this server accepts no connection and reads
/// no terminal: it receives the state part (each wait bounded by `Intervals::takeover_wait`), takes the terminals
/// from the keeper, builds them paused with their screens, restores the layout keeping every id and says `Ready`.
/// What comes with the terminals degrades step by step (see `router::takeover`'s fallback steps). Once `Released`
/// came, it resumes every terminal, listens on the listeners it was handed (or binds its own, `Upgrade::bind_own`)
/// and tells the keeper it took over. A stop asked on `shutdown` before then aborts.
///
/// # Errors
/// As [`run`]. A takeover that does not happen is not an error: [`Served::Aborted`].
pub fn take_over(
    cfg: ServerConfig,
    upgrade: Upgrade,
    shutdown: Receiver<()>,
) -> Result<Served, ServerError> {
    let waits = cfg.exit_waits;
    let now = router::Moment::read();
    let plan = ListenPlan {
        router: cfg.inbox.sender(),
        epoch: now.at,
        budget: cfg.queue_budget,
        latency: Arc::new(KeyStamps::new(cfg.latency_trace)),
        shutdown: shutdown_listener,
        handshake: waits.handshake,
    };
    let state = Router::new(cfg, now, shutdown, Arc::clone(&plan.latency))?;
    spawn_router(move || state.run_takeover(upgrade, plan))
}

/// Runs `router` on the router thread and waits for it to end.
fn spawn_router(
    router: impl FnOnce() -> RouterEnd + Send + 'static,
) -> Result<Served, ServerError> {
    thread::Builder::new()
        .name("jetty-router".into())
        .spawn(router)
        .map_err(|source| ServerError::Thread {
            what: "router",
            source,
        })
        .and_then(|h| match h.join() {
            Ok(RouterEnd::Clean) => Ok(Served::Stopped),
            Ok(RouterEnd::HandedOver) => Ok(Served::HandedOver),
            Ok(RouterEnd::Aborted) => Ok(Served::Aborted),
            // Ended after a panic no terminal could be blamed for (one that escaped the loop's containment
            // included: the router thread's guard handles it as such), or that guard itself panicked, unwinding
            // through the router.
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

    /// A panic past the router's containment, with a keeper that keeps the terminals: the router thread still
    /// returns, and the server reports the terminals left to the keeper, so the caller exits at once.
    #[test]
    fn an_escaped_panic_with_a_keeping_keeper_is_left_to_the_keeper() {
        let mut cfg = router::test_support::config();
        let _keeper = router::test_support::keeping_keeper(&mut cfg);
        let mut h = router::test_support::RouterHarness::new(cfg);
        h.attach(1, jetty_protocol::AttachTo::Default);
        let r = h.into_router();

        let served = spawn_router(move || {
            r.run_guarded(|_| panic!("injected: a panic past the turn's containment"))
        });

        assert!(
            matches!(served, Err(ServerError::TerminalsLeftToKeeper)),
            "{served:?}"
        );
    }
}
