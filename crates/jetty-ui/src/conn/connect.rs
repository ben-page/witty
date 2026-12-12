//! Connecting to the server at its socket path, starting it first when
//! nobody listens.

use std::io;
use std::path::Path;
use std::thread;
use std::time::Duration;

use jetty_platform::{ConnectError, Stream};

use super::server_process::ServerProcess;
use super::{ConnectRequest, Connection, SocketTransport, UiError};

/// How long to keep retrying after starting the server, counted in the
/// waits between tries.
const START_WAIT: Duration = Duration::from_secs(2);
const BACKOFF_START: Duration = Duration::from_millis(20);
const BACKOFF_MAX: Duration = Duration::from_millis(200);

/// Connects to the server at the default socket path, starting it with
/// `start` first if nobody is listening: the [`Connect`](super::Connect) the
/// composition root gives the window. `req` is passed to
/// `Connection::traced` over the socket.
///
/// # Errors
/// [`UiError`]: no server after `START_WAIT` (2 s of waits), `start`
/// failed, or the socket belongs to another user.
pub fn connect_or_start_server(
    start: impl FnOnce() -> io::Result<()>,
    req: ConnectRequest,
) -> Result<Connection, UiError> {
    let path = jetty_platform::socket_path().map_err(UiError::Connect)?;
    connect_or_start_at(&path, start, START_WAIT, &mut thread::sleep, req)
}

/// [`connect_or_start_server`] at `path`: after `start`, it tries again
/// until `wait` has gone by in the waits between tries, each made with
/// `sleep`.
pub(super) fn connect_or_start_at(
    path: &Path,
    start: impl FnOnce() -> io::Result<()>,
    wait: Duration,
    sleep: &mut dyn FnMut(Duration),
    req: ConnectRequest,
) -> Result<Connection, UiError> {
    let stream = match jetty_platform::connect_trusted_at(path) {
        Ok(s) => s,
        Err(ConnectError::Unreachable(first)) => {
            tracing::info!(error = %first, "no server running; starting one");
            start().map_err(UiError::StartServer)?;
            retry_connect(path, wait, sleep)?
        }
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
