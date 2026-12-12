//! The connection's two threads: the reader (the handshake, then every
//! message until the end, which it sends in-band) and the writer (the queued
//! messages, once the reader hands it the sending half).

use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use jetty_protocol::handshake::{ClientHello, HandshakeError, client_handshake};
use jetty_protocol::{ClientMsg, SUPPORTED_PROTOS, ServerMsg, validate_server_msg};

use super::transport::{RecvHalf, SendHalf};
use super::{Close, ConnState, Incoming, Repaint, Shared, lock};
use crate::latency::FrameStamps;

/// How often the reader wakes to check whether the connection was dropped.
const POLL: Duration = Duration::from_millis(100);

/// What the reader does after handling one message.
pub(super) enum Next {
    Continue,
    Stop,
}

/// What the reader thread starts with: the transport's two halves, what
/// ends it, and where the sending half goes once the handshake succeeded.
pub(super) struct Ends<R, S> {
    pub(super) rx: R,
    pub(super) tx: S,
    pub(super) close: Arc<dyn Close>,
    pub(super) welcomed: Sender<S>,
}

/// Runs the handshake, then (once welcomed, after handing the sending half
/// to the writer) reads until the connection ends, however it ends; then
/// closes the transport: the writer stops, and nothing is sent to a dead
/// connection. A handshake that failed drops the sending half unsent, which
/// ends a writer still waiting for it.
pub(super) fn read_loop<R: RecvHalf, S: SendHalf>(
    ends: Ends<R, S>,
    shared: &Shared,
    hello: ClientHello,
    incoming: &Sender<Incoming>,
    repaint: &Repaint,
    trace: &FrameStamps,
) {
    let Ends {
        mut rx,
        mut tx,
        close,
        welcomed,
    } = ends;
    let ok = handshake(&mut rx, &mut tx, shared, hello, SUPPORTED_PROTOS);
    if !shared.stop.load(Ordering::SeqCst) {
        if !ok {
            // The handshake recorded how it ended; the window learns it in-band too.
            let _ = incoming.send(Incoming::End(lock(&shared.state).clone()));
        }
        repaint.call();
    }
    if ok {
        // Cannot fail while the writer waits; a writer already gone needs nothing.
        let _ = welcomed.send(tx);
        read_until_end(&mut rx, shared, incoming, repaint, trace);
    }
    close.close();
}

/// Runs [`client_handshake`] over the two halves and records its outcome in
/// `shared`: `Ready` at the negotiated version, `Incompatible`, or
/// `ServerGone` (a hang-up, an invalid answer, anything but `Welcome`).
/// Returns whether the server welcomed this client.
///
/// The wait for the answer checks `shared.stop` every [`POLL`], as the read
/// loop does, so a connection dropped while it waits ends it (the drop also
/// closes the transport, which wakes a blocked read or write); a dropped
/// connection's outcome is not kept.
pub(super) fn handshake<R: RecvHalf, S: SendHalf>(
    rx: &mut R,
    tx: &mut S,
    shared: &Shared,
    hello: ClientHello,
    supported: &[u32],
) -> bool {
    let recv = || {
        while !shared.stop.load(Ordering::SeqCst) {
            match rx.recv_timeout(POLL) {
                Ok(None) => {}
                Ok(Some(msg)) => {
                    if let Err(e) = validate_server_msg(&msg) {
                        tracing::warn!(error = %e, "invalid message from server; treating it as gone");
                        return Err(io::Error::new(io::ErrorKind::InvalidData, e));
                    }
                    return Ok(Some(msg));
                }
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "the connection was dropped",
        ))
    };
    let outcome = client_handshake(|m| tx.send(m), recv, hello, supported);
    if shared.stop.load(Ordering::SeqCst) {
        return false;
    }
    match outcome {
        Ok(welcomed) => {
            rx.welcomed();
            shared.proto.store(welcomed.proto, Ordering::SeqCst);
            *lock(&shared.state) = ConnState::Ready;
            true
        }
        Err(HandshakeError::Incompatible {
            server_proto,
            server_version,
        }) => {
            shared.end_with(ConnState::Incompatible {
                server_version,
                server_proto,
            });
            false
        }
        Err(e @ (HandshakeError::NotWelcome | HandshakeError::HungUp | HandshakeError::Io(_))) => {
            tracing::debug!(error = %e, "handshake failed");
            shared.end_with(ConnState::ServerGone);
            false
        }
    }
}

fn read_until_end<R: RecvHalf>(
    rx: &mut R,
    shared: &Shared,
    incoming: &Sender<Incoming>,
    repaint: &Repaint,
    trace: &FrameStamps,
) {
    while !shared.stop.load(Ordering::SeqCst) {
        match rx.recv_timeout(POLL) {
            Ok(None) => {}
            Ok(Some(msg)) => {
                if trace.on()
                    && let ServerMsg::TermUpdate(u) = &msg
                {
                    trace.received(u.seq, jetty_platform::monotonic_ns());
                }
                let next = handle(msg, shared, incoming);
                repaint.call();
                if matches!(next, Next::Stop) {
                    return;
                }
            }
            Err(e) => {
                tracing::debug!(error = %e, "connection read ended");
                end(shared, incoming, ConnState::ServerGone);
                repaint.call();
                return;
            }
        }
    }
}

/// Ends the connection as `state` (a known end is kept): the state first,
/// for callers that only ask, then the end as the window's last item. The
/// reader stops after it, so it is sent once.
pub(super) fn end(shared: &Shared, incoming: &Sender<Incoming>, state: ConnState) {
    shared.end_with(state);
    let state = lock(&shared.state).clone();
    // A window gone takes nothing more.
    let _ = incoming.send(Incoming::End(state));
}

/// Applies one server message after the handshake: validation,
/// `WindowClosed` and `HandedOff` (the end), or delivery to the UI.
pub(super) fn handle(msg: ServerMsg, shared: &Shared, incoming: &Sender<Incoming>) -> Next {
    if let Err(e) = validate_server_msg(&msg) {
        tracing::warn!(error = %e, "invalid message from server; treating it as gone");
        end(shared, incoming, ConnState::ServerGone);
        return Next::Stop;
    }
    match msg {
        // The handshake's answers come once, before this loop: another is out of order.
        ServerMsg::Welcome { .. } | ServerMsg::Incompatible { .. } => {
            tracing::warn!("a handshake answer after the handshake; treating the server as gone");
            end(shared, incoming, ConnState::ServerGone);
            Next::Stop
        }
        ServerMsg::WindowClosed => {
            end(shared, incoming, ConnState::Closed);
            Next::Stop
        }
        ServerMsg::HandedOff => {
            end(shared, incoming, ConnState::HandedOff);
            Next::Stop
        }
        // The rest go to the UI (`app/session.rs` dispatches them; it ignores a `Synced`, as the window sends no
        // `Sync`).
        other @ (ServerMsg::Workspace(_)
        | ServerMsg::Synced { .. }
        | ServerMsg::TermUpdate(_)
        | ServerMsg::SelectedText { .. }
        | ServerMsg::ClosedSessions(_)
        | ServerMsg::ForegroundBusy { .. }
        | ServerMsg::Notice { .. }
        | ServerMsg::OpenWindow { .. }
        | ServerMsg::TabDropOffered { .. }
        | ServerMsg::Workspaces(_)
        | ServerMsg::RepoOffer { .. }
        | ServerMsg::Activity { .. }
        | ServerMsg::ActivityOutput { .. }
        | ServerMsg::ConsentRequest(_)
        | ServerMsg::TerminalNotification(_)
        | ServerMsg::Overview(_)
        | ServerMsg::Raise { .. }
        | ServerMsg::OpenOverview { .. }
        | ServerMsg::OverviewRequest(_)
        | ServerMsg::Span { .. }
        | ServerMsg::SearchResult { .. }
        | ServerMsg::NeedsYou { .. }
        | ServerMsg::SearchMatches { .. }
        | ServerMsg::SizeReleased { .. }
        | ServerMsg::Link { .. }) => {
            if incoming.send(Incoming::Msg(other)).is_err() {
                return Next::Stop;
            }
            Next::Continue
        }
    }
}

/// Writes queued messages until one fails. The writer never classifies the
/// end of the connection: the server may have sent `WindowClosed` or
/// `HandedOff` just before hanging up, and only the reader, which drains
/// those buffered messages and then sees end of stream, can tell. It does
/// not close the transport either, so the reader keeps what is buffered.
/// It stops once the connection is no longer connecting or ready (the reader
/// ended): queued messages are not written. Returning drops the queue's
/// receiver: later sends are discarded.
///
/// It holds no sending half until the reader's handshake succeeded and
/// handed it over (`welcomed`), so it writes nothing before; a handshake that
/// failed, or a connection dropped first, drops the half unsent and the
/// writer returns.
pub(super) fn write_loop<S: SendHalf>(
    shared: &Shared,
    welcomed: &Receiver<S>,
    outgoing: &Receiver<ClientMsg>,
) {
    let Ok(mut tx) = welcomed.recv() else {
        return;
    };
    for msg in outgoing {
        if !shared.live() {
            return;
        }
        if let Err(e) = tx.send(&msg) {
            tracing::debug!(error = %e, "connection write failed");
            return;
        }
    }
}
