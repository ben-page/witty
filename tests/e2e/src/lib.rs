//! End-to-end tests, headless: `jetty-ui`'s production connection
//! ([`Connection`] over the socket, [`over_socket`], with its own reader and
//! writer threads) against the real server ([`run_with_shutdown`]) on a socket in a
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

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use jetty_protocol::{AttachTo, ClientEnv, ServerMsg};
use jetty_pty::testing::ScriptedSpawner;
use jetty_server::{Served, ServerConfig, ServerError, run_with_shutdown};
use jetty_ui::latency::FrameStamps;
use jetty_ui::{ConnState, ConnectRequest, Connection, Incoming, ServerStart, over_socket};
use tempfile::TempDir;

/// The upper bound of every wait. Generous, so a loaded machine does not fail
/// a test.
pub const LIVENESS: Duration = Duration::from_secs(20);

/// How long a wait sleeps between two looks: a polling interval, never a
/// synchronisation point.
const POLL: Duration = Duration::from_millis(5);

/// How long a server waits for a connection's whole handshake: longer than any test runs, so a handshake a test
/// holds ends by what the test does, never by the server's own deadline. It also bounds an exiting server's wait for
/// a window it welcomed that has not attached yet: a test that leaves one so fails at [`LIVENESS`], in the drop.
const HANDSHAKE_WAIT: Duration = Duration::from_secs(600);

/// A real server on scripted terminals, listening on a socket in a
/// temporary runtime folder. Dropping it ends the server and waits for it.
pub struct Server {
    socket: PathBuf,
    terminals: Arc<ScriptedSpawner>,
    shutdown: Sender<()>,
    done: Receiver<Result<Served, ServerError>>,
    /// The server's thread, joined once it has ended.
    thread: Option<thread::JoinHandle<()>>,
    /// Removed with the last server in it, after that server returned (fields drop after [`Drop::drop`]).
    _runtime: Arc<TempDir>,
}

impl Server {
    /// [`Self::start_in`] a runtime folder of its own ([`runtime_folder`]).
    ///
    /// # Panics
    /// As [`runtime_folder`] and [`Self::start_in`].
    #[must_use]
    pub fn start() -> Self {
        Self::start_in(runtime_folder())
    }

    /// Starts [`run_with_shutdown`] with [`ServerConfig::for_tests`] on a
    /// thread of its own, its socket in `runtime`: a server started where
    /// an earlier one exited listens at the same path. It is listening when
    /// this returns: a connect waits in the socket's backlog until the
    /// server accepts it. Its wait for a connection's handshake outlasts
    /// any test (`HANDSHAKE_WAIT`).
    ///
    /// # Panics
    /// The socket (another server listens at it) or the server's thread cannot be set up.
    #[must_use]
    pub fn start_in(runtime: Arc<TempDir>) -> Self {
        let dir = jetty_platform::runtime_dir_in(runtime.path()).expect("the runtime folder");
        let socket = jetty_platform::socket_path_in(&dir);
        let listener = jetty_platform::listen_at(&socket).expect("listen on the socket");
        let terminals = ScriptedSpawner::new();
        let mut cfg = ServerConfig::for_tests();
        cfg.spawner = terminals.clone();
        cfg.exit_waits.handshake = HANDSHAKE_WAIT;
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
            Ok(Ok(_)) => {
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

/// A temporary runtime folder for [`Server::start_in`], only this user's.
///
/// # Panics
/// It cannot be made.
#[must_use]
pub fn runtime_folder() -> Arc<TempDir> {
    let dir = tempfile::Builder::new()
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir()
        .expect("a temporary runtime folder");
    Arc::new(dir)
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
    over_socket(
        stream,
        ConnectRequest {
            attach,
            launch: None,
            env: ClientEnv::default(),
            repaint: Box::new(|| {}),
            trace: Arc::new(FrameStamps::new(false)),
            start: ServerStart::IfNoneAnswers,
        },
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
/// `what` after [`LIVENESS`], or as soon as the connection's end arrives.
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
        for item in conn.try_iter() {
            match item {
                Incoming::Msg(m) => {
                    found = pick(&m);
                    if found.is_some() {
                        return true;
                    }
                }
                Incoming::End(state) => panic!("{what}: the connection ended ({state:?})"),
            }
        }
        false
    });
    found.expect("`wait_until` returned, so a value was picked")
}

/// Takes everything `conn` hands up until its end, which comes last: the
/// messages before it, in order, and the state it ended in.
///
/// # Panics
/// No end within [`LIVENESS`].
#[must_use]
pub fn wait_end(conn: &Connection) -> (Vec<ServerMsg>, ConnState) {
    let mut msgs = Vec::new();
    let mut end = None;
    wait_until("the connection's end", || {
        for item in conn.try_iter() {
            match item {
                Incoming::Msg(m) => msgs.push(m),
                Incoming::End(state) => {
                    end = Some(state);
                    return true;
                }
            }
        }
        false
    });
    (
        msgs,
        end.expect("`wait_until` returned, so the end arrived"),
    )
}
