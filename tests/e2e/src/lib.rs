//! End-to-end tests, headless: `jetty-ui`'s production connection
//! ([`Connection`] over [`SocketTransport`], with its own reader and writer
//! threads) against the real server ([`run_with_shutdown`]) on a socket in a
//! temporary runtime folder. The server runs [`ServerConfig::for_tests`]:
//! scripted terminals ([`ScriptedSpawner`]) and a store that discards. No
//! window, no `egui` context and no GPU device: the tests read what the
//! connection hands up, as the app's frame loop would.
//!
//! Every wait is bounded by [`LIVENESS`] and only guards against a hang; no
//! test relies on it for timing.
// `allow`, not `expect`: the lib's own test build (`cfg(test)`) allows `expect` already (clippy.toml).
#![allow(
    clippy::expect_used,
    reason = "a test harness: a setup step that fails fails the test that called it"
)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use jetty_protocol::{AttachTo, ClientEnv, ServerMsg};
use jetty_pty::testing::ScriptedSpawner;
use jetty_server::{ServerConfig, ServerError, run_with_shutdown};
use jetty_ui::{Close, Connection, RecvHalf, SocketTransport, Transport};
use tempfile::TempDir;

/// The upper bound of every wait. Generous, so a loaded machine does not fail
/// a test.
pub const LIVENESS: Duration = Duration::from_secs(20);

/// How long a wait sleeps between two looks: a polling interval, never a
/// synchronisation point.
const POLL: Duration = Duration::from_millis(5);

/// A real server on scripted terminals, listening on a socket in its own
/// temporary runtime folder. Dropping it ends the server and waits for it.
pub struct Server {
    socket: PathBuf,
    terminals: Arc<ScriptedSpawner>,
    shutdown: Sender<()>,
    done: Receiver<Result<(), ServerError>>,
    /// The server's thread, joined once it has ended.
    thread: Option<thread::JoinHandle<()>>,
    /// Removed after the server returned (fields drop after [`Drop::drop`]).
    _runtime: TempDir,
}

impl Server {
    /// Starts [`run_with_shutdown`] with [`ServerConfig::for_tests`] on a
    /// thread of its own. It is listening when this returns: a connect
    /// waits in the socket's backlog until the server accepts it.
    ///
    /// # Panics
    /// The runtime folder, the socket or the server's thread cannot be set up.
    #[must_use]
    pub fn start() -> Self {
        let runtime = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()
            .expect("a temporary runtime folder");
        let dir = jetty_platform::runtime_dir_in(runtime.path()).expect("the runtime folder");
        let socket = jetty_platform::socket_path_in(&dir);
        let listener = jetty_platform::listen_at(&socket).expect("listen on the socket");
        let terminals = ScriptedSpawner::new();
        let mut cfg = ServerConfig::for_tests();
        cfg.spawner = terminals.clone();
        let (shutdown, shutdown_rx) = bounded(1);
        let (done_tx, done) = bounded(1);
        let thread = thread::Builder::new()
            .name("e2e-server".into())
            .spawn(move || {
                let _ = done_tx.send(run_with_shutdown(listener, cfg, shutdown_rx));
            })
            .expect("start the server's thread");
        Self {
            socket,
            terminals,
            shutdown,
            done,
            thread: Some(thread),
            _runtime: runtime,
        }
    }

    /// The socket the server listens on.
    #[must_use]
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// The scripted terminals: a test drives a terminal's output, and reads
    /// what the server wrote to it, through its script.
    #[must_use]
    pub fn terminals(&self) -> &ScriptedSpawner {
        &self.terminals
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.shutdown.try_send(());
        let outcome = self.done.recv_timeout(LIVENESS);
        // A test that already fails says why; a second panic would abort.
        if thread::panicking() {
            return;
        }
        match outcome {
            Ok(Ok(())) => {
                if let Some(t) = self.thread.take() {
                    let _ = t.join();
                }
            }
            Ok(Err(e)) => panic!("the server returned an error: {e}"),
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(t) = self.thread.take() {
                    let _ = t.join();
                }
                panic!("the server's thread ended without a result (it panicked)");
            }
            Err(RecvTimeoutError::Timeout) => {
                panic!("the server did not exit within {LIVENESS:?}")
            }
        }
    }
}

/// Connects a window to `server` through `jetty-ui`'s production
/// connection: `Hello`, then `Attach { to: attach }`, on the connection's own
/// threads.
///
/// # Panics
/// As [`connect_to`].
#[must_use]
pub fn connect(server: &Server, attach: AttachTo) -> Connection {
    connect_to(server.socket(), attach)
}

/// [`connect`] to whatever listens at `socket` (a test's own listener
/// included).
///
/// # Panics
/// Nothing listens at `socket`, or the connection's threads cannot start.
#[must_use]
pub fn connect_to(socket: &Path, attach: AttachTo) -> Connection {
    let stream = jetty_platform::connect_at(socket).expect("connect to the socket");
    Connection::new(
        SocketTransport::new(stream),
        attach,
        None,
        ClientEnv::default(),
        Box::new(|| {}),
    )
    .expect("start the connection's threads")
}

/// Polls `cond` until it holds, failing with `what` after [`LIVENESS`].
///
/// # Panics
/// `cond` still does not hold after [`LIVENESS`].
pub fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIVENESS;
    while !cond() {
        assert!(Instant::now() < deadline, "{what}: not within {LIVENESS:?}");
        thread::sleep(POLL);
    }
}

/// Takes what `conn` handed up until `pick` returns a value, and returns it.
/// The messages before it are passed to `pick` and dropped. Fails with
/// `what` after [`LIVENESS`], or as soon as the connection ended.
///
/// # Panics
/// Nothing picked within [`LIVENESS`], or the connection ended first.
pub fn wait_for<T>(
    conn: &Connection,
    what: &str,
    mut pick: impl FnMut(&ServerMsg) -> Option<T>,
) -> T {
    let mut found = None;
    wait_until(what, || {
        found = conn.try_iter().find_map(|m| pick(&m));
        assert!(
            found.is_some() || conn_live(conn),
            "{what}: the connection ended ({:?})",
            conn.state()
        );
        found.is_some()
    });
    found.expect("`wait_until` returned, so a value was picked")
}

/// Whether the connection can still carry messages.
fn conn_live(conn: &Connection) -> bool {
    matches!(
        conn.state(),
        jetty_ui::ConnState::Connecting | jetty_ui::ConnState::Ready
    )
}

/// A [`Transport`] that hands up everything its inner transport does,
/// unchanged, and records each server message it hands up.
///
/// It exists for one test, the `Sync` barrier: `jetty-ui`'s [`Connection`]
/// drops `Synced` in its reader (nothing in the app sends `Sync`), so
/// [`Connection::try_iter`] never yields one. Below the connection the
/// `Synced` is still seen, after the reader thread read it from the
/// production socket transport. Plan 17 may pass `Synced` up; then this goes.
pub struct Tap<T> {
    inner: T,
    seen: Sender<ServerMsg>,
}

impl<T: Transport> Transport for Tap<T> {
    type Rx = TapRx<T::Rx>;
    type Tx = T::Tx;

    fn split(self) -> (Self::Rx, Self::Tx, Arc<dyn Close>) {
        let (rx, tx, close) = self.inner.split();
        let rx = TapRx {
            inner: rx,
            seen: self.seen,
        };
        (rx, tx, close)
    }
}

/// A [`Tap`]'s receiving half: records each message its inner half hands up.
pub struct TapRx<R> {
    inner: R,
    seen: Sender<ServerMsg>,
}

impl<R: RecvHalf> RecvHalf for TapRx<R> {
    fn recv_timeout(&mut self, d: Duration) -> io::Result<Option<ServerMsg>> {
        let got = self.inner.recv_timeout(d)?;
        if let Some(m) = &got {
            // A test that stopped looking drops the receiver; the connection goes on.
            let _ = self.seen.send(m.clone());
        }
        Ok(got)
    }

    fn welcomed(&mut self) {
        self.inner.welcomed();
    }
}

/// [`connect`] over a [`Tap`] on the production socket transport: the
/// connection, and every server message its reader read, in order (the
/// handshake's answer included).
///
/// # Panics
/// As [`connect_to`].
#[must_use]
pub fn connect_tapped(server: &Server, attach: AttachTo) -> (Connection, Receiver<ServerMsg>) {
    let stream = jetty_platform::connect_at(server.socket()).expect("connect to the socket");
    let (seen, tapped) = unbounded();
    let tap = Tap {
        inner: SocketTransport::new(stream),
        seen,
    };
    let conn = Connection::new(tap, attach, None, ClientEnv::default(), Box::new(|| {}))
        .expect("start the connection's threads");
    (conn, tapped)
}

/// Reads what a [`Tap`] recorded until `pick` returns a value, and returns
/// it.
///
/// # Panics
/// Nothing picked within [`LIVENESS`], or the connection is gone (its
/// threads ended and dropped the tap) before.
pub fn wait_tapped<T>(
    tapped: &Receiver<ServerMsg>,
    what: &str,
    mut pick: impl FnMut(&ServerMsg) -> Option<T>,
) -> T {
    let deadline = Instant::now() + LIVENESS;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match tapped.recv_timeout(left) {
            Ok(m) => {
                if let Some(v) = pick(&m) {
                    return v;
                }
            }
            Err(e) => panic!("{what}: {e} (within {LIVENESS:?})"),
        }
    }
}
