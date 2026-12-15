//! Connecting to the server at its socket path, starting it first when
//! nobody listens.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use jetty_platform::{ConnectError, PlatformError, Stream};
use jetty_protocol::{AttachTo, ClientEnv, LaunchSpec};

use super::server_process::ServerProcess;
use super::{Connection, SocketTransport, UiError};
use crate::latency::FrameStamps;

/// How long to keep retrying after starting the server, counted in the
/// waits between tries.
const START_WAIT: Duration = Duration::from_secs(2);
/// How long a connect that never starts the server ([`ServerStart::Never`], and [`ServerStart::IfSocketGone`] while
/// the socket file stays) keeps retrying, counted in the waits between tries: past the upgrade's new server's own
/// waits for the older server to exit (5 s) and for its locks (10 s), after which that server binds the socket itself
/// (ADR-0037). Meanwhile nobody listens, and a server started then would take the lock the new one needs.
pub const AWAIT_SERVER: Duration = Duration::from_secs(20);
const BACKOFF_START: Duration = Duration::from_millis(20);
const BACKOFF_MAX: Duration = Duration::from_millis(200);

/// Connects the window, starting the server if needed: built by the
/// composition root (`apps/client`: [`connect_or_start_server`] with the
/// server's start), called on the window's background connect thread, never
/// on the UI thread.
pub type Connect = Arc<dyn Fn(ConnectRequest) -> Result<Connection, UiError> + Send + Sync>;

/// Whether a connect may start the server when nobody listens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ServerStart {
    /// Start it, then wait for it to answer: a launch, and the window's Restart.
    #[default]
    IfNoneAnswers,
    /// Never start one; wait up to [`AWAIT_SERVER`] for one to answer: a window an upgrade relaunched, and the
    /// window that ran the upgrade. The upgrade's new server binds the socket once the older one let go of it; a
    /// server started meanwhile would take the lock it needs (ADR-0037).
    Never,
    /// Retry a connection cut before its `Welcome` (an exiting server accepted it, then sent nothing).
    ///
    /// Retry like [`Self::Never`] while the socket file exists: an upgrade's step 3 keeps it (`Listening::release`),
    /// and a crash leaves it stale. Start a server as soon as a connect finds no socket file, because a clean exit
    /// removes it (`jetty-platform`'s `ipc.rs` `bind` doc, `jetty-server`'s `run.rs`). A server started then waits for
    /// the finishing one's lock (`apps/server`'s `state_lock.rs` `take_lock`). When the upgrade holds starts
    /// (`reconnect_start` is `Never`), the retry stays [`Self::Never`].
    ///
    /// A stale file from a crash makes the retry wait the whole [`AWAIT_SERVER`], then the window shows its banner,
    /// whose Reconnect starts a server (`listen_at` replaces the stale file).
    IfSocketGone,
}

/// What the window asks a [`Connect`] for: what `Connection::traced` takes
/// besides the transport.
pub struct ConnectRequest {
    /// What `Attach` asks for.
    pub attach: AttachTo,
    /// The workspace's first launch, if the attach creates one.
    pub launch: Option<LaunchSpec>,
    /// This client's session variables.
    pub env: ClientEnv,
    /// Wakes the window after each message or state change.
    pub repaint: Box<dyn Fn() + Send>,
    /// The latency trace's arrival stamps.
    pub trace: Arc<FrameStamps>,
    /// Whether the connect may start the server.
    pub start: ServerStart,
}

/// Connects to the server at the default socket path, starting it with
/// `start` first if nobody is listening and `req.start` allows it (else waiting
/// up to [`AWAIT_SERVER`] for one): the [`Connect`] the
/// composition root gives the window. `req` is passed to
/// `Connection::traced` over the socket.
///
/// # Errors
/// [`UiError`]: no server after `START_WAIT` (2 s of waits; [`AWAIT_SERVER`]
/// without a start), `start` failed, or the socket belongs to another user.
pub fn connect_or_start_server(
    start: impl FnOnce() -> io::Result<()>,
    req: ConnectRequest,
) -> Result<Connection, UiError> {
    let path = jetty_platform::socket_path().map_err(UiError::Connect)?;
    connect_or_start_at(&path, start, START_WAIT, &mut thread::sleep, req)
}

/// [`connect_or_start_server`] at `path`: after `start`, it tries again
/// until `wait` has gone by in the waits between tries, each made with
/// `sleep`. When `req.start` is [`ServerStart::Never`] it starts nothing and
/// tries again until [`AWAIT_SERVER`] has gone by; [`ServerStart::IfSocketGone`]
/// does too, until a try finds no socket file (`await_or_start`).
///
/// Public for `tests/e2e`, which connects at a path of its own; not API.
///
/// # Errors
/// As [`connect_or_start_server`].
#[doc(hidden)]
pub fn connect_or_start_at(
    path: &Path,
    start: impl FnOnce() -> io::Result<()>,
    wait: Duration,
    sleep: &mut dyn FnMut(Duration),
    req: ConnectRequest,
) -> Result<Connection, UiError> {
    let stream = match jetty_platform::connect_trusted_at(path) {
        Ok(s) => s,
        Err(ConnectError::Unreachable(first)) => match req.start {
            ServerStart::IfNoneAnswers => {
                tracing::info!(error = %first, "no server running; starting one");
                start().map_err(UiError::StartServer)?;
                retry_connect(path, wait, sleep)?
            }
            ServerStart::Never => {
                tracing::info!(error = %first, "no server answers yet; waiting for one");
                retry_connect(path, AWAIT_SERVER, sleep)?
            }
            ServerStart::IfSocketGone => {
                tracing::info!(error = %first, "no server answers yet; waiting for one while its socket stays");
                await_or_start(path, start, wait, sleep)?
            }
        },
        Err(ConnectError::UntrustedPeer) => return Err(UiError::UntrustedPeer),
    };
    over_socket(stream, req)
}

/// A connection over `stream`, just connected, for what `req` asks: the
/// process serving it is pinned first (see `ServerProcess::serving`), so
/// the connection can stop it.
///
/// # Errors
/// A connection thread could not be started.
pub fn over_socket(stream: Stream, req: ConnectRequest) -> Result<Connection, UiError> {
    let server = ServerProcess::serving(&stream);
    let ConnectRequest {
        attach,
        launch,
        env,
        repaint,
        trace,
        start: _,
    } = req;
    Ok(Connection::traced(
        SocketTransport::new(stream),
        attach,
        launch,
        env,
        repaint,
        trace,
    )?
    .with_server(server))
}

/// Tries to connect at `path` until it answers, waiting with `sleep`
/// between tries (see [`Backoff`]); it gives up once the waits add up to
/// `wait`.
fn retry_connect(
    path: &Path,
    wait: Duration,
    sleep: &mut dyn FnMut(Duration),
) -> Result<Stream, UiError> {
    let mut backoff = Backoff::new(wait);
    loop {
        match jetty_platform::connect_trusted_at(path) {
            Ok(s) => return Ok(s),
            Err(ConnectError::UntrustedPeer) => return Err(UiError::UntrustedPeer),
            Err(ConnectError::Unreachable(e)) => {
                if !backoff.wait(sleep) {
                    return Err(UiError::Connect(e));
                }
            }
        }
    }
}

/// [`ServerStart::IfSocketGone`]'s connect: tries at `path` as [`retry_connect`] does for up to [`AWAIT_SERVER`],
/// and on the first try that finds no socket file ([`socket_gone`]) runs `start`, then tries again until `wait` has
/// gone by.
///
/// # Errors
/// [`UiError`]: nobody answered within [`AWAIT_SERVER`] while the socket file stayed, or within `wait` after the
/// start; `start` failed; or the socket belongs to another user.
fn await_or_start(
    path: &Path,
    start: impl FnOnce() -> io::Result<()>,
    wait: Duration,
    sleep: &mut dyn FnMut(Duration),
) -> Result<Stream, UiError> {
    let mut backoff = Backoff::new(AWAIT_SERVER);
    loop {
        match jetty_platform::connect_trusted_at(path) {
            Ok(s) => return Ok(s),
            Err(ConnectError::UntrustedPeer) => return Err(UiError::UntrustedPeer),
            Err(ConnectError::Unreachable(e)) if socket_gone(&e) => {
                tracing::info!(error = %e, "the server's socket is gone; starting a server");
                start().map_err(UiError::StartServer)?;
                return retry_connect(path, wait, sleep);
            }
            Err(ConnectError::Unreachable(e)) => {
                if !backoff.wait(sleep) {
                    return Err(UiError::Connect(e));
                }
            }
        }
    }
}

/// Whether a failed connect found no socket file: the server that had it exited cleanly (it removes the file).
fn socket_gone(e: &PlatformError) -> bool {
    matches!(e, PlatformError::Io { source, .. } if source.kind() == io::ErrorKind::NotFound)
}

/// The waits between connect tries: from [`BACKOFF_START`], doubling up to [`BACKOFF_MAX`], until they add up to a
/// bound.
struct Backoff {
    /// The waits so far.
    waited: Duration,
    /// The next wait.
    next: Duration,
    /// What the waits may add up to.
    bound: Duration,
}

impl Backoff {
    fn new(bound: Duration) -> Self {
        Self {
            waited: Duration::ZERO,
            next: BACKOFF_START,
            bound,
        }
    }

    /// Waits the next wait with `sleep`; `false`, without waiting, once the waits add up to the bound.
    fn wait(&mut self, sleep: &mut dyn FnMut(Duration)) -> bool {
        if self.waited >= self.bound {
            return false;
        }
        sleep(self.next);
        self.waited += self.next;
        self.next = (self.next * 2).min(BACKOFF_MAX);
        true
    }
}
