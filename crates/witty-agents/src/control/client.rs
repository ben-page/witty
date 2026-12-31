//! The client's end of the control socket: an agent's MCP server or its waiting hook.

use std::fmt;
use std::io;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant};

use witty_platform::{ConnectError, PlatformError, Stream, connect_trusted_at, shutdown_stream};

use super::wire::{
    ControlReply, ControlRequest, LineReader, REPLY_LINE_MAX, REQUEST_LINE_MAX, to_line, write_line,
};

/// The first pause between two attempts to connect; each is twice as long as the one before.
const RETRY_FIRST: Duration = Duration::from_millis(20);
/// The longest pause between two attempts.
const RETRY_LONGEST: Duration = Duration::from_millis(500);
/// How long the server may take to read a request.
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

/// A connection to the control socket. Dropping it hangs up.
pub struct ControlClient {
    stream: Arc<Stream>,
    lines: LineReader,
}

/// Acts on a [`ControlClient`]'s connection from another thread, while the client waits for a reply: closes it, or
/// answers a question. It does not keep the connection open.
#[derive(Clone)]
pub struct ControlCloser(Weak<Stream>);

impl ControlClient {
    /// Connects to the server at `path`. While the socket is missing or refuses (no server, or one that an upgrade
    /// is replacing), it tries again for `retry_for`; zero tries once. Blocks for as long.
    ///
    /// # Errors
    /// The last attempt's failure; `PermissionDenied` at once when another user's process answers.
    pub fn connect(path: &Path, retry_for: Duration) -> io::Result<Self> {
        let started = Instant::now();
        let mut pause = RETRY_FIRST;
        loop {
            let failed = match connect_trusted_at(path) {
                Ok(stream) => {
                    return Ok(Self {
                        stream: Arc::new(stream),
                        lines: LineReader::new(REPLY_LINE_MAX),
                    });
                }
                Err(e @ ConnectError::UntrustedPeer) => {
                    return Err(io::Error::new(io::ErrorKind::PermissionDenied, e));
                }
                Err(ConnectError::Unreachable(PlatformError::Io { source, .. })) => source,
                Err(ConnectError::Unreachable(e)) => return Err(io::Error::other(e)),
            };
            let left = retry_for.saturating_sub(started.elapsed());
            let may_come = matches!(
                failed.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            );
            if !may_come || left.is_zero() {
                return Err(failed);
            }
            thread::sleep(pause.min(left));
            pause = (pause * 2).min(RETRY_LONGEST);
        }
    }

    /// A handle that closes this connection from another thread.
    #[must_use]
    pub fn closer(&self) -> ControlCloser {
        ControlCloser(Arc::downgrade(&self.stream))
    }

    /// Sends `request`. When the server has already closed the connection this succeeds, and
    /// [`recv`](Self::recv) then gives the reason the server left, or its end.
    ///
    /// # Errors
    /// `InvalidInput`, with nothing sent, for a request whose line is over 128 KiB; `TimedOut` when the server does
    /// not read it; another write failure.
    pub fn send(&mut self, request: &ControlRequest) -> io::Result<()> {
        write_request(&self.stream, request)
    }

    /// The next reply, for as long as it takes.
    ///
    /// # Errors
    /// `UnexpectedEof` when the connection closed, from either end: the request may have been carried out;
    /// `InvalidData` for a reply this build does not know; another read failure.
    pub fn recv(&mut self) -> io::Result<ControlReply> {
        let line = match self.lines.next(&self.stream, None) {
            Ok(Some(line)) => line,
            Ok(None) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Err(e) if is_closed(&e) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Err(e) => return Err(e),
        };
        // The parser's own error could quote the line.
        serde_json::from_slice(&line).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a reply this version of Witty does not know",
            )
        })
    }
}

impl fmt::Debug for ControlClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Bytes already read can hold message text.
        f.debug_struct("ControlClient").finish_non_exhaustive()
    }
}

impl ControlCloser {
    /// Closes the connection: the server sees its peer leave. A [`ControlClient::recv`] under way, or a later one,
    /// first returns the complete replies that had already arrived, then `UnexpectedEof`.
    pub fn close(&self) {
        if let Some(stream) = self.0.upgrade() {
            // Fails only when the connection is closed already.
            let _ = shutdown_stream(&stream);
        }
    }

    /// Sends the user's answer to the [`ControlReply::Ask`] that the client got, as [`ControlRequest::Answer`] has it.
    /// Call it only while a question is open, when the client itself sends nothing. On a closed connection this
    /// succeeds, as [`ControlClient::send`] does.
    ///
    /// # Errors
    /// As [`ControlClient::send`].
    pub fn answer(&self, action: &str) -> io::Result<()> {
        let action = action.to_owned();
        match self.0.upgrade() {
            Some(stream) => write_request(&stream, &ControlRequest::Answer { action }),
            None => Ok(()),
        }
    }
}

impl fmt::Debug for ControlCloser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ControlCloser").finish_non_exhaustive()
    }
}

/// Writes `request`. One that the other end no longer takes is no failure.
fn write_request(stream: &Stream, request: &ControlRequest) -> io::Result<()> {
    let line = to_line(request, REQUEST_LINE_MAX)?;
    match write_line(stream, &line, SEND_TIMEOUT) {
        Err(e) if is_closed(&e) => Ok(()),
        sent => sent,
    }
}

/// Whether the other end closed: a peer that closes with input unread resets the connection.
fn is_closed(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::mpsc;

    /// How long a test waits for what must happen before failing.
    const WAIT: Duration = Duration::from_secs(60);

    fn request() -> ControlRequest {
        ControlRequest::Answer {
            action: "accept".to_owned(),
        }
    }

    /// A client connected to a server that a test plays by hand.
    fn pair() -> (ControlClient, UnixStream) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let client = ControlClient::connect(&path, Duration::ZERO).unwrap();
        let (server, _) = listener.accept().unwrap();
        server.set_read_timeout(Some(WAIT)).unwrap();
        (client, server)
    }

    #[test]
    fn a_connect_waits_for_a_socket_that_is_missing_or_refuses() {
        for stale in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("control.sock");
            if stale {
                // Its file stays, and connecting to it is refused.
                drop(UnixListener::bind(&path).unwrap());
            }
            let (done, connected) = mpsc::channel();
            let client = thread::spawn({
                let path = path.clone();
                move || done.send(ControlClient::connect(&path, WAIT).map(drop))
            });
            assert!(
                connected.recv_timeout(Duration::from_millis(100)).is_err(),
                "it gave up at once"
            );
            let _ = std::fs::remove_file(&path);
            let _listener = UnixListener::bind(&path).unwrap();
            connected.recv_timeout(WAIT).unwrap().unwrap();
            client.join().unwrap().unwrap();
        }
    }

    #[test]
    fn a_connect_gives_up_after_its_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.sock");
        for retry_for in [Duration::ZERO, Duration::from_millis(120)] {
            let started = Instant::now();
            let failed = ControlClient::connect(&path, retry_for).err().unwrap();
            assert_eq!(failed.kind(), io::ErrorKind::NotFound);
            assert!(started.elapsed() >= retry_for);
        }
    }

    /// A failure that waiting does not mend is not waited for.
    #[test]
    fn a_connect_that_cannot_succeed_fails_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x".repeat(200));
        let failed = ControlClient::connect(&path, Duration::MAX).err().unwrap();
        assert_ne!(failed.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn requests_and_replies_cross() {
        let (mut client, mut server) = pair();
        client.send(&request()).unwrap();
        let want = b"{\"op\":\"answer\",\"action\":\"accept\"}\n";
        let mut got = vec![0; want.len()];
        server.read_exact(&mut got).unwrap();
        assert_eq!(got, want);
        // Two replies in one write, one with a field from a later build.
        server
            .write_all(b"{\"op\":\"replaced\",\"later\":1}\n{\"op\":\"notice\",\"text\":\"x\"}\n")
            .unwrap();
        assert_eq!(client.recv().unwrap(), ControlReply::Replaced);
        assert_eq!(
            client.recv().unwrap(),
            ControlReply::Notice {
                text: "x".to_owned()
            }
        );
        drop(server);
        assert_eq!(
            client.recv().unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn an_unknown_reply_is_an_error_that_does_not_quote_it() {
        let (mut client, mut server) = pair();
        server
            .write_all(b"{\"op\":\"launch code 0000\"}\n")
            .unwrap();
        let failed = client.recv().unwrap_err();
        assert_eq!(failed.kind(), io::ErrorKind::InvalidData);
        assert!(!format!("{failed} {failed:?}").contains("launch"));
    }

    /// A full server answers and closes without reading: its reason must still reach the caller.
    #[test]
    fn a_server_that_closed_before_the_request_still_gives_its_reason() {
        let (mut client, mut server) = pair();
        server
            .write_all(b"{\"op\":\"error\",\"code\":\"busy\",\"text\":\"Later.\"}\n")
            .unwrap();
        drop(server);
        client.send(&request()).unwrap();
        assert_eq!(
            client.recv().unwrap(),
            ControlReply::error("busy", "Later.")
        );
        assert_eq!(
            client.recv().unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn a_request_over_the_limit_is_not_sent() {
        let (mut client, mut server) = pair();
        let long = ControlRequest::Answer {
            action: "x".repeat(REQUEST_LINE_MAX),
        };
        assert_eq!(
            client.send(&long).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        drop(client);
        let mut got = Vec::new();
        server.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"");
    }

    #[test]
    fn another_thread_closes_a_blocked_recv() {
        let (mut client, mut server) = pair();
        let closer = client.closer();
        let (done, ended) = mpsc::channel();
        thread::spawn(move || {
            let got = client.recv().map_err(|e| e.kind());
            done.send((got, client)).unwrap();
        });
        assert!(ended.recv_timeout(Duration::from_millis(100)).is_err());
        closer.close();
        let (got, _client) = ended.recv_timeout(WAIT).unwrap();
        assert_eq!(got, Err(io::ErrorKind::UnexpectedEof));
        assert_eq!(server.read(&mut [0; 1]).unwrap(), 0, "the server sees it");
        closer.close();
    }

    #[test]
    fn another_thread_answers_while_recv_waits() {
        let (mut client, mut server) = pair();
        let closer = client.closer();
        let waiting = thread::spawn(move || client.recv().map_err(|e| e.kind()));
        closer.answer("accept").unwrap();
        let want = b"{\"op\":\"answer\",\"action\":\"accept\"}\n";
        let mut got = vec![0; want.len()];
        server.read_exact(&mut got).unwrap();
        assert_eq!(got, want);
        server.write_all(b"{\"op\":\"replaced\"}\n").unwrap();
        assert_eq!(waiting.join().unwrap(), Ok(ControlReply::Replaced));
        // Its client is gone, so there is nobody to answer any more.
        closer.answer("accept").unwrap();
    }

    #[test]
    fn a_closer_does_not_keep_the_connection_open() {
        let (client, mut server) = pair();
        let closer = client.closer();
        drop(client);
        assert_eq!(server.read(&mut [0; 1]).unwrap(), 0);
        closer.close();
    }
}
