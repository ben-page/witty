//! Connecting to the server at its socket path, starting it first when
//! nobody listens.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use jetty_platform::{ConnectError, Stream};
use jetty_protocol::{AttachTo, ClientEnv, LaunchSpec};

use super::{ConnectRequest, Connection, SocketTransport, UiError};
use crate::latency::FrameStamps;

/// How long to keep retrying after starting the server.
const START_WAIT: Duration = Duration::from_secs(2);
const BACKOFF_START: Duration = Duration::from_millis(20);
const BACKOFF_MAX: Duration = Duration::from_millis(200);

/// Connects to the server at the default socket path, starting it with
/// `start` first if nobody is listening: the [`Connect`] the composition
/// root gives the window. `req` is passed to [`Connection::traced`] over the
/// socket.
///
/// # Errors
/// [`UiError`]: no server after [`START_WAIT`], `start` failed, or the
/// socket belongs to another user.
pub fn connect_or_start_server(
    start: impl FnOnce() -> io::Result<()>,
    req: ConnectRequest,
) -> Result<Connection, UiError> {
    let path = jetty_platform::socket_path().map_err(UiError::Connect)?;
    let ConnectRequest {
        attach,
        launch,
        env,
        repaint,
        trace,
    } = req;
    connect_or_start_at(
        &path, start, START_WAIT, attach, launch, env, repaint, trace,
    )
}

#[expect(
    clippy::too_many_arguments,
    reason = "what `connect_or_start_server` takes, plus the socket path and the wait the tests set"
)]
pub(super) fn connect_or_start_at(
    path: &Path,
    start: impl FnOnce() -> io::Result<()>,
    wait: Duration,
    attach: AttachTo,
    launch: Option<LaunchSpec>,
    env: ClientEnv,
    repaint: Box<dyn Fn() + Send>,
    trace: Arc<FrameStamps>,
) -> Result<Connection, UiError> {
    let stream = match jetty_platform::connect_trusted_at(path) {
        Ok(s) => s,
        Err(ConnectError::Unreachable(first)) => {
            tracing::info!(error = %first, "no server running; starting one");
            start().map_err(UiError::StartServer)?;
            retry_connect(path, wait)?
        }
        Err(ConnectError::UntrustedPeer) => return Err(UiError::UntrustedPeer),
    };
    Connection::traced(
        SocketTransport::new(stream),
        attach,
        launch,
        env,
        repaint,
        trace,
    )
}

fn retry_connect(path: &Path, wait: Duration) -> Result<Stream, UiError> {
    let deadline = Instant::now() + wait;
    let mut backoff = BACKOFF_START;
    loop {
        match jetty_platform::connect_trusted_at(path) {
            Ok(s) => return Ok(s),
            Err(ConnectError::UntrustedPeer) => return Err(UiError::UntrustedPeer),
            Err(ConnectError::Unreachable(e)) if Instant::now() >= deadline => {
                return Err(UiError::Connect(e));
            }
            Err(ConnectError::Unreachable(_)) => {
                thread::sleep(backoff);
                backoff = (backoff * 2).min(BACKOFF_MAX);
            }
        }
    }
}
