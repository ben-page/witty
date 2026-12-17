//! The transport a [`Connection`](super::Connection) runs over, and its
//! implementation over the server's local socket.
//!
//! The socket transport is the one outside the tests. A transport is split once, when the connection starts, into two owned
//! halves and what ends it: the reader thread owns the receiving half, and
//! the sending half for the handshake, which it then hands to the writer
//! thread. Neither half is shared, so neither needs a lock; ending the
//! transport ([`Close`]) is the one shared part.

use std::any::Any;
use std::io::{self, Read};
use std::sync::Arc;

use witty_platform::{Stream, shutdown_stream};
use witty_protocol::{
    ClientMsg, FrameReader, MAX_HANDSHAKE_FRAME, MAX_SERVER_FRAME, ServerMsg, write_client_msg,
};

/// A message channel to the server, split once into its two halves.
pub(crate) trait Transport: Send + 'static {
    /// The receiving half.
    type Rx: RecvHalf;
    /// The sending half.
    type Tx: SendHalf;

    /// Splits the transport: the receiving half, the sending half, and what
    /// ends both.
    fn split(self) -> (Self::Rx, Self::Tx, Arc<dyn Close>);
}

/// A transport's receiving half, owned by the connection's reader thread.
pub(crate) trait RecvHalf: Send + 'static {
    /// Blocks until the next message. End of stream, including the one
    /// [`Close::close`] causes, is `Err(ErrorKind::UnexpectedEof)`.
    ///
    /// # Errors
    /// End of stream, a broken connection, or an undecodable message.
    fn recv(&mut self) -> io::Result<ServerMsg>;

    /// The handshake succeeded: later messages are read under the server's
    /// frame cap (the answer was read under the handshake's). Default: nothing.
    fn welcomed(&mut self) {}
}

/// A transport's sending half: the reader thread writes the handshake with
/// it, then hands it to the writer thread.
pub(crate) trait SendHalf: Send + 'static {
    /// Sends one message.
    ///
    /// # Errors
    /// The connection is broken.
    fn send(&mut self, m: &ClientMsg) -> io::Result<()>;
}

/// Ends a transport from any thread: a receive blocked on the other half
/// wakes, and the server sees the connection close.
pub(crate) trait Close: Any + Send + Sync {
    /// Ends the transport: a [`RecvHalf::recv`] blocked on it, or called
    /// after it, returns end of stream. The reader waits with no timeout, so
    /// this is what wakes it when the connection is dropped. Calling it again
    /// does nothing more.
    fn close(&self);
}

/// A [`Transport`] over the server's local socket.
pub(crate) struct SocketTransport {
    stream: Stream,
}

impl SocketTransport {
    /// Wraps a connected stream.
    #[must_use]
    pub(crate) fn new(stream: Stream) -> Self {
        Self { stream }
    }
}

impl Transport for SocketTransport {
    type Rx = SocketRx;
    type Tx = SocketTx;

    fn split(self) -> (SocketRx, SocketTx, Arc<dyn Close>) {
        let stream = Arc::new(self.stream);
        let rx = SocketRx {
            // The first frame is the handshake's answer; `welcomed` raises the limit once the handshake succeeded.
            reader: FrameReader::with_limit(SharedStream(Arc::clone(&stream)), MAX_HANDSHAKE_FRAME),
        };
        let tx = SocketTx(Arc::clone(&stream));
        (rx, tx, Arc::new(SocketClose(stream)))
    }
}

/// The socket's receiving half: the frame reader and its buffer.
pub(crate) struct SocketRx {
    reader: FrameReader<SharedStream>,
}

impl RecvHalf for SocketRx {
    fn recv(&mut self) -> io::Result<ServerMsg> {
        // No read timeout: the read blocks until a frame, the server's
        // hang-up, or `SocketClose`'s shutdown, which ends it as end of stream.
        self.reader
            .read_msg::<ServerMsg>()?
            .ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
    }

    fn welcomed(&mut self) {
        self.reader.set_limit(MAX_SERVER_FRAME);
    }
}

/// The socket's sending half. Only its owner writes, so frames never
/// interleave.
pub(crate) struct SocketTx(Arc<Stream>);

impl SendHalf for SocketTx {
    fn send(&mut self, m: &ClientMsg) -> io::Result<()> {
        write_client_msg(&mut &*self.0, m)
    }
}

/// Shuts the socket down both ways.
struct SocketClose(Arc<Stream>);

impl Close for SocketClose {
    fn close(&self) {
        // On Linux, `shutdown` of an `AF_UNIX` stream does not fail while
        // this `Arc` keeps its fd open (#415): `EBADF` and `ENOTSOCK` need a
        // closed or non-socket fd, `EINVAL` a bad `how` (this is
        // `SHUT_RDWR`), and `AF_UNIX` never returns `ENOTCONN`, even after
        // the peer closed (whose reads see end of stream already). So a
        // blocked read always wakes, and the error is ignored.
        let _ = shutdown_stream(&self.0);
    }
}

/// `&Stream` is `Read`; this makes the shared stream `Read` by value.
pub(super) struct SharedStream(pub(super) Arc<Stream>);

impl Read for SharedStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}
