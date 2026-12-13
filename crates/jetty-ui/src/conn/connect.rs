//! Connecting to the server at its socket path, starting it first when
//! nobody listens.

use std::io;
use std::path::Path;
use std::thread;
use std::time::Duration;

use jetty_platform::{ConnectError, Stream};

use super::server_process::ServerProcess;
use super::{ConnectRequest, Connection, ServerStart, SocketTransport, UiError};

/// How long to keep retrying after starting the server, counted in the
/// waits between tries.
const START_WAIT: Duration = Duration::from_secs(2);
/// How long a connect that never starts the server ([`ServerStart::Never`]) keeps retrying, counted in the waits
/// between tries: past the upgrade's new server's own waits for the older server to exit (5 s) and for its locks
/// (10 s), after which that server binds the socket itself (ADR-0037). Meanwhile nobody listens, and a server
/// started then would take the lock the new one needs.
pub const AWAIT_SERVER: Duration = Duration::from_secs(20);
const BACKOFF_START: Duration = Duration::from_millis(20);
const BACKOFF_MAX: Duration = Duration::from_millis(200);

/// Connects to the server at the default socket path, starting it with
/// `start` first if nobody is listening and `req.start` allows it (else waiting
/// up to [`AWAIT_SERVER`] for one): the [`Connect`](super::Connect) the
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
/// tries again until [`AWAIT_SERVER`] has gone by.
pub(super) fn connect_or_start_at(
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
/// between tries, the wait doubling up to [`BACKOFF_MAX`]; it gives up once
/// the waits add up to `wait`.
fn retry_connect(
    path: &Path,
    wait: Duration,
    sleep: &mut dyn FnMut(Duration),
) -> Result<Stream, UiError> {
    let mut waited = Duration::ZERO;
    let mut backoff = BACKOFF_START;
    loop {
        match jetty_platform::connect_trusted_at(path) {
            Ok(s) => return Ok(s),
            Err(ConnectError::UntrustedPeer) => return Err(UiError::UntrustedPeer),
            Err(ConnectError::Unreachable(e)) if waited >= wait => {
                return Err(UiError::Connect(e));
            }
            Err(ConnectError::Unreachable(_)) => {
                sleep(backoff);
                waited += backoff;
                backoff = (backoff * 2).min(BACKOFF_MAX);
            }
        }
    }
}
