//! The connection's two threads: the reader (the handshake, then every
//! message until the end, which it sends in-band) and the writer (the queued
//! messages and flush markers, once the reader hands it the sending half).

use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crossbeam_channel::{Receiver, Sender};
use witty_protocol::handshake::{ClientHello, HandshakeError, client_handshake};
use witty_protocol::{ClientMsg, SUPPORTED_PROTOS, ServerMsg, validate_server_msg};

use super::transport::{RecvHalf, SendHalf};
use super::{Close, ConnState, Incoming, Repaint, Shared, lock};
use crate::latency::FrameStamps;

/// What the writer's queue carries: a message for the server, or a flush marker, which the writer answers once it
/// reaches it, so after every message queued before it is written ([`Connection::flush`](super::Connection::flush)).
pub(super) enum Out {
    Msg(ClientMsg),
    Flush(Sender<()>),
}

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
    let ok = handshake(&mut rx, &mut tx, shared, incoming, hello, SUPPORTED_PROTOS);
    if !shared.stop.load(Ordering::SeqCst) {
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
/// `shared`: `Ready` at the negotiated version, or an end queued on
/// `incoming` too ([`end`]): `Incompatible`, or `ServerGone` (a hang-up, an
/// invalid answer, anything but `Welcome`). Returns whether the server
/// welcomed this client.
///
/// The wait for the answer checks `shared.stop` before it blocks; a
/// connection dropped while it waits closes the transport, which wakes a
/// blocked read with end of stream and fails a blocked write (a broken
/// pipe). A dropped connection's outcome is not kept.
pub(super) fn handshake<R: RecvHalf, S: SendHalf>(
    rx: &mut R,
    tx: &mut S,
    shared: &Shared,
    incoming: &Sender<Incoming>,
    hello: ClientHello,
    supported: &[u32],
) -> bool {
    let recv = || {
        if shared.stop.load(Ordering::SeqCst) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "the connection was dropped",
            ));
        }
        match rx.recv() {
            Ok(msg) => {
                if let Err(e) = validate_server_msg(&msg) {
                    tracing::warn!(error = %e, "invalid message from server; treating it as gone");
                    return Err(io::Error::new(io::ErrorKind::InvalidData, e));
                }
                Ok(Some(msg))
            }
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
            Err(e) => Err(e),
        }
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
            end(
                shared,
                incoming,
                ConnState::Incompatible {
                    server_version,
                    server_proto,
                },
            );
            false
        }
        Err(e @ (HandshakeError::NotWelcome | HandshakeError::HungUp | HandshakeError::Io(_))) => {
            tracing::debug!(error = %e, "handshake failed");
            end(shared, incoming, ConnState::ServerGone);
            false
        }
    }
}

/// Reads until the connection ends. The read blocks with no timeout: the
/// server's next message wakes it, or its hang-up, or the transport's close
/// when the connection is dropped. So it looks at `shared.stop` after each
/// message, and an error after the drop (the close's end of stream) ends the
/// reader without an end: a dropped connection's outcome is not kept.
fn read_until_end<R: RecvHalf>(
    rx: &mut R,
    shared: &Shared,
    incoming: &Sender<Incoming>,
    repaint: &Repaint,
    trace: &FrameStamps,
) {
    loop {
        match rx.recv() {
            // Dropped: what arrived (or the close's end of stream) is not kept.
            _ if shared.stop.load(Ordering::SeqCst) => return,
            Ok(msg) => {
                if trace.on()
                    && let ServerMsg::TermUpdate(u) = &msg
                {
                    trace.received(u.seq, witty_platform::monotonic_ns());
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

/// Ends the connection as `state` (a known end is kept): the state and the
/// window's last item, [`Incoming::End`], change together
/// ([`Shared::end_with`]). The reader stops after it, so it is sent once.
pub(super) fn end(shared: &Shared, incoming: &Sender<Incoming>, state: ConnState) {
    shared.end_with(state, incoming);
}

/// Applies one server message after the handshake: validation,
/// `WindowClosed` and `HandedOff` (the end), `Exiting` (the connection's
/// flag), or delivery to the UI.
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
        // The server decided to exit: kept as the connection's flag (`Connection::server_exiting`), which the
        // window reads once the close comes; the window is handed nothing.
        ServerMsg::Exiting => {
            shared.exiting.store(true, Ordering::SeqCst);
            Next::Continue
        }
        // The rest go to the UI (`app/session.rs` dispatches them; a `Synced` answers the `Sync` the window sends
        // after each tab pick).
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
        | ServerMsg::ConsentWithdrawn { .. }
        | ServerMsg::TerminalNotification(_)
        | ServerMsg::Overview(_)
        | ServerMsg::Raise { .. }
        | ServerMsg::OpenOverview { .. }
        | ServerMsg::OverviewRequest(_)
        | ServerMsg::Span { .. }
        | ServerMsg::SearchResult { .. }
        | ServerMsg::NeedsYou { .. }
        | ServerMsg::WittyMode { .. }
        | ServerMsg::SearchMatches { .. }
        | ServerMsg::QuickMatches { .. }
        | ServerMsg::AgentMessages { .. }
        | ServerMsg::Link { .. }
        | ServerMsg::Upgrading
        | ServerMsg::Relaunch { .. }
        | ServerMsg::UpgradeAborted { .. }
        | ServerMsg::CloseAsks { .. }
        | ServerMsg::GitEvent { .. }
        | ServerMsg::GitResult { .. }
        | ServerMsg::GitChanged { .. }
        | ServerMsg::Installed { .. }
        | ServerMsg::GitExpired { .. }
        | ServerMsg::LayoutPanels { .. }
        | ServerMsg::HostingResult { .. }
        | ServerMsg::ClipboardQuestion { .. }
        | ServerMsg::ClipboardWrite { .. }
        | ServerMsg::Placed { .. }) => {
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
///
/// A flush marker is answered when the writer reaches it, so only once it
/// holds the sending half and has written every message queued before it.
/// A writer that returns drops the markers still queued, which answers their
/// flushes `false` at once.
pub(super) fn write_loop<S: SendHalf>(
    shared: &Shared,
    welcomed: &Receiver<S>,
    outgoing: &Receiver<Out>,
) {
    let Ok(mut tx) = welcomed.recv() else {
        return;
    };
    for out in outgoing {
        if !shared.live() {
            return;
        }
        match out {
            Out::Msg(msg) => {
                if let Err(e) = tx.send(&msg) {
                    tracing::debug!(error = %e, "connection write failed");
                    return;
                }
            }
            // A flush that gave up waiting has let go of its end: nothing to answer.
            Out::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}
