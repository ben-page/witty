//! The helper's connection to the server: attaches as the tray (`AttachTo::Tray`) over an already connected
//! socket. It never starts a server: without one there is nothing to show.
//!
//! After the handshake two threads serve the socket: `witty-tray-read` validates each server message and queues
//! it (unbounded, so the server never sees a slow reader and never drops the tray for it), and `witty-tray-write`
//! writes what the service queues.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use std::io::Read;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use witty_platform::{Stream, peer_is_us, set_read_timeout, shutdown_stream};
use witty_protocol::handshake::{ClientHello, HandshakeError, client_handshake};
use witty_protocol::{
    AttachTo, ClientEnv, ClientMsg, FrameReader, MAX_HANDSHAKE_FRAME, MAX_SERVER_FRAME,
    SUPPORTED_PROTOS, ServerMsg, WireToken, validate_server_msg, write_client_msg,
};

use crate::TrayError;

/// How long the server has to answer `Hello`.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// The queues of a tray connection.
#[derive(Debug)]
pub struct TrayConnection {
    /// Messages to the server; dropping every sender ends the writer once it has written the rest.
    pub out: Sender<ClientMsg>,
    /// Messages from the server; closes when the connection ends or the server sends something invalid.
    pub incoming: Receiver<ServerMsg>,
    /// Closes (never receives) once the writer has finished: wait on it before exiting so a last `Detach` is
    /// written.
    pub flushed: Receiver<()>,
    /// Why the reader stopped; one value, sent before `incoming` closes (so once `incoming` has closed, a
    /// `try_recv` finds it). Never sent when the receiving side went away first.
    pub read_end: Receiver<ReadEnd>,
}

/// Why the reader of the server connection stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadEnd {
    /// The server hung up, or the connection broke.
    Closed,
    /// The server sent a message that fails validation or does not decode.
    Refused,
}

/// `&Stream` is `Read`; this makes the shared stream `Read` by value.
struct SharedStream(Arc<Stream>);

impl Read for SharedStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.0).read(buf)
    }
}

/// Attaches to the server on `stream` as the tray: checks the server runs as this user, sends `Hello`,
/// waits up to 5 s for `Welcome`, sends `Attach { to: Tray { launch_token } }` (the token the server launched this
/// helper with, `None` when started by hand), then starts the reader and writer threads.
///
/// # Errors
/// [`TrayError::UntrustedPeer`] when another user owns the socket; [`TrayError::Incompatible`] when the server
/// speaks another protocol version; [`TrayError::Handshake`] when it hangs up, stays silent or answers with
/// something other than `Welcome`; [`TrayError::Io`] when writing or a thread fails.
pub fn connect_tray(
    stream: Stream,
    launch_token: Option<WireToken>,
) -> Result<TrayConnection, TrayError> {
    if !peer_is_us(&stream) {
        return Err(TrayError::UntrustedPeer);
    }
    let stream = Arc::new(stream);
    let mut reader =
        FrameReader::with_limit(SharedStream(Arc::clone(&stream)), MAX_HANDSHAKE_FRAME);
    // A read timeout bounds only the wait for the answer; the writes are not timed.
    set_read_timeout(&stream, Some(HANDSHAKE_TIMEOUT))?;
    let hello = ClientHello {
        client_version: env!("CARGO_PKG_VERSION").into(),
        attach: AttachTo::Tray { launch_token },
        launch: None,
        env: ClientEnv::default(),
    };
    client_handshake(
        |m| write_client_msg(&mut &*stream, m),
        || reader.read_msg::<ServerMsg>(),
        hello,
        SUPPORTED_PROTOS,
    )
    .map_err(tray_error)?;
    set_read_timeout(&stream, None)?;
    // Welcomed: the answer was read as a handshake frame, the rest under the server's cap.
    reader.set_limit(MAX_SERVER_FRAME);

    let (in_tx, incoming) = unbounded();
    let (end_tx, read_end) = bounded(1);
    thread::Builder::new()
        .name("witty-tray-read".into())
        .spawn(move || {
            // Sent before `in_tx` drops (at the end of this closure), so a closed `incoming` has it ready.
            let _ = end_tx.send(read_loop(&mut reader, &in_tx));
        })?;
    let (out, out_rx) = unbounded::<ClientMsg>();
    let (done, flushed) = bounded::<()>(0);
    thread::Builder::new()
        .name("witty-tray-write".into())
        .spawn(move || {
            write_loop(&stream, &out_rx);
            drop(done);
        })?;
    Ok(TrayConnection {
        out,
        incoming,
        flushed,
        read_end,
    })
}

/// What the handshake error says when the server closed the connection.
const HUNG_UP: &str = "the server hung up";

/// A failed handshake as the tray reports it: staying silent past the timeout is a failed handshake, as is hanging up
/// or answering with something other than `Welcome`; any other I/O failure is an I/O error.
fn tray_error(e: HandshakeError) -> TrayError {
    match e {
        HandshakeError::Incompatible {
            server_proto,
            server_version,
        } => TrayError::Incompatible {
            server_version,
            server_proto,
        },
        HandshakeError::NotWelcome => TrayError::Handshake("the server did not start with Welcome"),
        HandshakeError::HungUp => TrayError::Handshake(HUNG_UP),
        HandshakeError::Io(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) =>
        {
            TrayError::Handshake("the server did not answer")
        }
        HandshakeError::Io(e) => TrayError::Io(e),
    }
}

/// Queues every valid server message until the stream ends, breaks, or carries a message that fails validation
/// or does not decode, and says which. Returning closes `incoming` (the sender drops with the caller's closure).
fn read_loop(reader: &mut FrameReader<SharedStream>, incoming: &Sender<ServerMsg>) -> ReadEnd {
    loop {
        match reader.read_msg::<ServerMsg>() {
            Ok(Some(msg)) => {
                if let Err(e) = validate_server_msg(&msg) {
                    tracing::warn!(error = %e, "invalid message from the server; ending");
                    return ReadEnd::Refused;
                }
                if incoming.send(msg).is_err() {
                    return ReadEnd::Closed;
                }
            }
            Ok(None) => {
                tracing::debug!("the server closed the connection");
                return ReadEnd::Closed;
            }
            // The framing reports an oversized frame and a body that does not decode as `InvalidData`; every
            // other error is the socket's.
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                tracing::warn!(error = %e, "undecodable message from the server; ending");
                return ReadEnd::Refused;
            }
            Err(e) => {
                tracing::debug!(error = %e, "the server connection broke");
                return ReadEnd::Closed;
            }
        }
    }
}

/// Writes queued messages until the queue closes or a write fails, then shuts the stream down (which also ends
/// the reader).
fn write_loop(stream: &Stream, outgoing: &Receiver<ClientMsg>) {
    for msg in outgoing {
        if let Err(e) = write_client_msg(&mut &*stream, &msg) {
            tracing::debug!(error = %e, "writing to the server failed");
            break;
        }
    }
    let _ = shutdown_stream(stream);
}

#[cfg(test)]
mod tests;
