//! The per-connection handshake: checks the peer, agrees a protocol version (`Hello`, then `Welcome` or
//! `Incompatible`), takes the window's `Attach` within one deadline, and hands the connection to its client threads.

use std::io::{self, Read};
use std::sync::Arc;
use std::time::Instant;

use crossbeam_channel::Sender;
use witty_core::WindowId;
use witty_platform::{Stream, peer_is_us, set_read_timeout};
use witty_protocol::{
    ClientMsg, FrameReader, MAX_CLIENT_FRAME, MAX_HANDSHAKE_FRAME, PROTO_VERSION, SUPPORTED_PROTOS,
    ServerMsg, WireText, WireVersion, pick_proto, validate_client_msg, write_msg,
};

use super::Welcoming;
use crate::client::{self, QueueBudget, SharedStream};
use crate::latency::KeyStamps;
use crate::router::RouterMsg;

/// This server's version string.
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The same deadline bounds Hello, Attach and the drain after a refusal.
/// A per-read timeout alone would let a peer keep the connection open by
/// sending one byte at a time.
#[derive(Clone, Copy)]
struct HandshakeReader<'a> {
    stream: &'a SharedStream,
    deadline: Instant,
}

impl Read for HandshakeReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        set_read_timeout(self.stream.get(), Some(left))?;
        self.stream.get().read(buf)
    }
}

/// Checks the peer, expects `Hello` within its handshake wait
/// ([`HANDSHAKE_TIMEOUT`](super::HANDSHAKE_TIMEOUT)), answers
/// `Welcome` (none once the server is exiting) or `Incompatible` (then
/// [`drain_then_close`]), expects `Attach` within the same deadline, then
/// hands the client to [`client::start`]. Any failure drops the connection.
pub(super) fn handshake(
    window: WindowId,
    stream: Stream,
    router: &Sender<RouterMsg>,
    welcoming: &Welcoming,
    epoch: Instant,
    budget: QueueBudget,
    latency: Arc<KeyStamps>,
) {
    let _span = tracing::info_span!("client", window = window.get()).entered();
    if !peer_is_us(&stream) {
        tracing::warn!("refused a connection from another user");
        return;
    }
    let shared = SharedStream::new(stream);
    let from_client = HandshakeReader {
        stream: &shared,
        deadline: Instant::now() + welcoming.handshake,
    };
    // Handshake frames are capped apart: a peer cannot claim more than the largest valid `Attach` before it said
    // `Hello`.
    let mut reader = FrameReader::with_limit(from_client, MAX_HANDSHAKE_FRAME);
    let mut writer = shared.clone();
    let hello = match reader.read_msg::<ClientMsg>() {
        Ok(Some(m)) => m,
        Ok(None) => return,
        Err(e) => {
            tracing::debug!(error = %e, "handshake failed");
            return;
        }
    };
    let ClientMsg::Hello { proto, .. } = &hello else {
        tracing::debug!("first message was not Hello");
        return;
    };
    if let Err(e) = validate_client_msg(&hello) {
        tracing::debug!(error = %e, "invalid Hello");
        return;
    }
    let Some(chosen) = pick_proto(SUPPORTED_PROTOS, *proto) else {
        tracing::info!(client_proto = proto, "incompatible client");
        let reply = ServerMsg::Incompatible {
            server_proto: PROTO_VERSION,
            server_version: WireVersion::cut(SERVER_VERSION),
        };
        match write_msg(&mut writer, &reply) {
            Ok(()) => drain_then_close(from_client),
            Err(e) => tracing::debug!(error = %e, "could not send Incompatible"),
        }
        return;
    };
    let welcome = ServerMsg::Welcome {
        proto: chosen,
        server_version: WireVersion::cut(SERVER_VERSION),
    };
    // Held until this handshake returns: by then its window is with the
    // router, or it gave up (see `Listening::welcomed`).
    let _welcomed = match welcoming.welcome(|| write_msg(&mut writer, &welcome)) {
        None => {
            tracing::debug!("the server is exiting; no Welcome");
            return;
        }
        Some((Err(e), _)) => {
            tracing::debug!(error = %e, "could not send Welcome");
            return;
        }
        Some((Ok(()), welcomed)) => welcomed,
    };
    let (to, launch, session_bus) = match reader.read_msg::<ClientMsg>() {
        Ok(Some(msg)) => {
            if let Err(e) = validate_client_msg(&msg) {
                tracing::warn!(error = %e, "invalid message after Hello; closing the connection");
                return;
            }
            let ClientMsg::Attach { to, launch, env } = msg else {
                tracing::debug!("message after Hello was not Attach");
                return;
            };
            (to, launch, env.session_bus.map(WireText::into_string))
        }
        Ok(None) => return,
        Err(e) => {
            tracing::debug!(error = %e, "handshake failed waiting for Attach");
            return;
        }
    };
    // Attach may have brought the next command into the frame buffer.
    let mut reader = reader.map_inner(|r| r.stream.clone());
    reader.set_limit(MAX_CLIENT_FRAME);
    if let Err(e) = set_read_timeout(shared.get(), None) {
        tracing::debug!(error = %e, "could not clear the handshake timeout");
        return;
    }
    if let Err(e) = client::start(
        window,
        to,
        launch,
        session_bus,
        &shared,
        reader,
        router,
        epoch,
        budget,
        latency,
    ) {
        tracing::warn!(error = %e, "could not start client threads");
    }
}

/// Ends a refused handshake without losing its last message: half-closes
/// the connection, so the client reads the reply and then the end of the
/// stream, and discards what the client sends until it closes or the
/// handshake deadline passes (the reads are bounded by it), then drops it.
///
/// A client sends `Hello` and `Attach` back to back. Closed at once, the
/// connection could fail the client's write of `Attach` (a broken pipe), or
/// reset its read once it has the reply, as the `Attach` lay unread: the
/// client would report a hang-up instead of the refusal.
fn drain_then_close(mut from_client: HandshakeReader<'_>) {
    if let Err(e) = from_client.stream.shutdown_write() {
        tracing::debug!(error = %e, "could not half-close a refused connection");
        return;
    }
    if let Err(e) = io::copy(&mut from_client, &mut io::sink()) {
        tracing::debug!(error = %e, "a refused connection ended without its end of stream");
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use std::thread;
    use std::time::Duration;

    use crossbeam_channel::bounded;
    use witty_platform::accept;

    use super::*;

    /// Even data ready to read cannot extend the refusal drain.
    #[test]
    fn an_expired_handshake_stops_the_drain_before_the_next_read() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("s.sock");
        let listener = witty_platform::listen_at(&path).expect("listen");
        let client = witty_platform::connect_at(&path).expect("connect");
        let mut stream = SharedStream::new(accept(&listener).expect("accept"));
        std::io::Write::write_all(&mut &client, b"x").expect("write");
        witty_platform::shutdown_stream_write(&client).expect("end");
        drain_then_close(HandshakeReader {
            stream: &stream,
            deadline: Instant::now(),
        });
        let mut byte = [0];
        stream.read_exact(&mut byte).expect("still unread");
        assert_eq!(byte, *b"x");
    }

    /// A refused client that holds its end open and sends nothing more is
    /// released at the handshake deadline: the drain is bounded by it.
    #[test]
    fn a_refused_client_that_never_closes_is_released_at_the_deadline() {
        // A wait that never fires on a loaded machine.
        const NEVER: Duration = Duration::from_secs(600);
        // Far longer than the 500 ms deadline, however loaded the machine.
        const RELEASED_WITHIN: Duration = Duration::from_secs(30);
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("s.sock");
        let listener = witty_platform::listen_at(&path).expect("listen");
        let client = witty_platform::connect_at(&path).expect("connect");
        let stream = accept(&listener).expect("accept");
        // Written before the handshake starts, so its short deadline only
        // ends the drain.
        let hello = ClientMsg::Hello {
            proto: PROTO_VERSION - 1,
            client_version: "past".into(),
        };
        write_msg(&mut &client, &hello).expect("send Hello");
        let (welcoming, _welcomed) = Welcoming::new(NEVER, Duration::from_millis(500));
        let (router, _router_rx) = crossbeam_channel::unbounded();
        let (done_tx, done) = bounded(1);
        thread::spawn(move || {
            handshake(
                WindowId::from(1),
                stream,
                &router,
                &welcoming,
                Instant::now(),
                QueueBudget::default(),
                Arc::new(KeyStamps::new(false)),
            );
            let _ = done_tx.send(());
        });
        set_read_timeout(&client, Some(NEVER)).expect("timeout");
        let mut reader = FrameReader::new(&client);
        assert!(matches!(
            reader.read_msg::<ServerMsg>().expect("read the refusal"),
            Some(ServerMsg::Incompatible { .. })
        ));
        assert!(
            reader
                .read_msg::<ServerMsg>()
                .expect("read the end")
                .is_none()
        );
        // The client keeps its end open: the handshake returns all the same.
        done.recv_timeout(RELEASED_WITHIN)
            .expect("the drain outlived the handshake deadline");
        drop(client);
    }
}
