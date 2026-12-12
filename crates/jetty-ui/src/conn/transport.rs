//! The transport a [`Connection`](super::Connection) runs over, and its
//! implementation over the server's local socket.

use std::io::{self, Read};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jetty_platform::{Stream, peer_pid, set_read_timeout, shutdown_stream};
use jetty_protocol::{
    ClientMsg, FrameReader, MAX_HANDSHAKE_FRAME, MAX_SERVER_FRAME, ServerMsg, write_client_msg,
};

use super::lock;
use super::server_process::{SERVER_NAME, ServerProcess, StopError, stop_process};

/// A bidirectional message channel to the server. Both methods take `&self`
/// so one thread can send while another waits to receive.
pub trait Transport: Send + Sync + 'static {
    /// Sends one message.
    ///
    /// # Errors
    /// The connection is broken.
    fn send(&self, m: &ClientMsg) -> io::Result<()>;

    /// Waits up to `d` for the next message. `Ok(None)` means the time ran
    /// out with nothing received. End of stream is
    /// `Err(ErrorKind::UnexpectedEof)`.
    ///
    /// # Errors
    /// End of stream, a broken connection, or an undecodable message.
    fn recv_timeout(&self, d: Duration) -> io::Result<Option<ServerMsg>>;

    /// Ends the connection, waking a blocked `recv_timeout`. Default: nothing.
    fn close(&self) {}

    /// The handshake succeeded: later messages are read under the server's
    /// frame cap (the answer was read under the handshake's). Default: nothing.
    fn welcomed(&self) {}

    /// Stops the server process: `SIGTERM`, then `SIGKILL` after `grace`.
    /// Default: [`StopError::Unsupported`].
    ///
    /// # Errors
    /// See [`StopError`].
    fn stop_server(&self, grace: Duration) -> Result<(), StopError> {
        let _ = grace;
        Err(StopError::Unsupported)
    }
}

/// A [`Transport`] over the server's local socket.
pub struct SocketTransport {
    stream: Arc<Stream>,
    reader: Mutex<FrameReader<SharedStream>>,
    /// One writer at a time, so frames never interleave.
    write_lock: Mutex<()>,
    /// The process serving the socket, pinned at connect; `None` if it could
    /// not be identified. Outlives the socket's end, so an incompatible
    /// server can be stopped after it hung up.
    server: Option<ServerProcess>,
}

/// `&Stream` is `Read`; this makes the shared stream `Read` by value.
pub(super) struct SharedStream(pub(super) Arc<Stream>);

impl Read for SharedStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl SocketTransport {
    /// Wraps a connected stream, and pins the process serving it (from the
    /// socket's peer credentials) so [`Transport::stop_server`] can stop it
    /// later without risk of hitting a recycled pid. Call it right after
    /// the connect.
    pub fn new(stream: Stream) -> Self {
        let server = match peer_pid(&stream).map(ServerProcess::open) {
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
        };
        let stream = Arc::new(stream);
        Self {
            // The first frame is the handshake's answer; `welcomed` raises the limit once the handshake succeeded.
            reader: Mutex::new(FrameReader::with_limit(
                SharedStream(Arc::clone(&stream)),
                MAX_HANDSHAKE_FRAME,
            )),
            stream,
            write_lock: Mutex::new(()),
            server,
        }
    }
}

impl Transport for SocketTransport {
    fn send(&self, m: &ClientMsg) -> io::Result<()> {
        let _one_writer = lock(&self.write_lock);
        write_client_msg(&mut &*self.stream, m)
    }

    fn recv_timeout(&self, d: Duration) -> io::Result<Option<ServerMsg>> {
        // A zero timeout would mean "block forever" to the OS.
        set_read_timeout(&self.stream, Some(d.max(Duration::from_millis(1))))?;
        let mut reader = lock(&self.reader);
        match reader.read_msg::<ServerMsg>() {
            Ok(m @ Some(_)) => Ok(m),
            Ok(None) => Err(io::ErrorKind::UnexpectedEof.into()),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    fn close(&self) {
        let _ = shutdown_stream(&self.stream);
    }

    fn welcomed(&self) {
        lock(&self.reader).set_limit(MAX_SERVER_FRAME);
    }

    fn stop_server(&self, grace: Duration) -> Result<(), StopError> {
        let p = self.server.as_ref().ok_or(StopError::Unsupported)?;
        stop_process(p, SERVER_NAME, grace)
    }
}
