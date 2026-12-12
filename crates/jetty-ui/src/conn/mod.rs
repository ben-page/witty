//! The client's connection to the server: a state machine over a
//! [`Transport`], so it can be tested without a socket.
//!
//! # Threads and the send path
//!
//! A [`Connection`] runs two threads. The reader first runs the handshake
//! ([`client_handshake`]: `Hello`, `Attach`, then the server's answer), then
//! pulls messages with `recv_timeout`, validates them, queues them for the UI
//! and calls the repaint callback. The writer drains an unbounded queue of
//! outgoing messages once the handshake succeeded, so what a window queued
//! before `Welcome` follows `Attach`, in order. [`Connection::send`] only
//! pushes onto that queue, so the UI thread never waits for the socket, even
//! when the server is slow to read. The cost is that a stalled server lets the
//! queue grow; input is small and the server is the user's own process, so
//! this is accepted over dropping keystrokes.
//!
//! Each thread owns one half of the [`Transport`]: the reader the receiving
//! half (and the sending half for the handshake), the writer the sending half
//! once the handshake succeeded. So a send goes out while the reader is
//! blocked waiting, with no lock between them.
//!
//! # The end arrives in-band
//!
//! How the connection ended (`WindowClosed`, `HandedOff`, a refusal, the
//! server gone) is the incoming channel's last item, [`Incoming::End`], sent
//! once by the reader as it stops. So the window learns it while draining,
//! after every message that arrived before it: an `OpenWindow` right before
//! `WindowClosed` is still carried out. [`Connection::state`] is for callers
//! that only ask (the launch's handoff); it changes as soon as the reader
//! meets the end.
//!
//! # One type, any transport
//!
//! [`Connection`] names no transport: its threads are generic over the one
//! they are started with, and the handle keeps only what it calls itself:
//! what closes the transport, and the server's pinned process. So the
//! window holds a connection of one type, and a test holds the same type
//! over an in-memory pair (`Connection::pair`, no thread): the window's
//! `send`, `drain` and `handle` run as they do over the socket.
//!
//! The window never connects itself: the composition root gives it a
//! [`Connect`] (in `apps/client`, [`connect_or_start_server`] with the
//! server's start).
//!
//! # Modules
//!
//! This module holds the state, [`Connection`] and its two threads;
//! `transport` the transport and its socket implementation;
//! `server_process` the server's pinned process and how it is stopped;
//! `connect` the connect (and start) at the socket path.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

mod connect;
mod server_process;
mod transport;

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use jetty_platform::PlatformError;
use jetty_protocol::handshake::{ClientHello, HandshakeError, client_handshake};
use jetty_protocol::{
    AttachTo, ClientEnv, ClientMsg, LaunchSpec, SUPPORTED_PROTOS, ServerMsg, validate_server_msg,
};

use crate::latency::FrameStamps;

pub use connect::connect_or_start_server;
pub use connect::over_socket;
pub(crate) use server_process::STOP_GRACE;
use server_process::ServerProcess;
pub use server_process::StopError;
pub(crate) use transport::{Close, RecvHalf, SendHalf, SocketTransport, Transport};

/// Where the connection stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnState {
    /// `Hello` sent, no answer yet.
    Connecting,
    /// The server accepted the handshake.
    Ready,
    /// The server speaks another protocol version.
    Incompatible {
        /// The server's version string.
        server_version: String,
        /// The server's protocol version: lower than
        /// [`jetty_protocol::PROTO_VERSION`] means an older server, which the
        /// client may stop and replace.
        server_proto: u32,
    },
    /// The connection ended without the server saying why: it stopped, it
    /// crashed, or it sent something invalid.
    ServerGone,
    /// The server closed this window on purpose (`WindowClosed`); the app
    /// should exit.
    Closed,
    /// The server carried out this launch's request in another window
    /// (`HandedOff`, single window mode); the process exits without a window
    /// of its own.
    HandedOff,
}

/// What the connection hands the window, in arrival order: the server's
/// messages, then once, last, how the connection ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Incoming {
    /// A message from the server, after the handshake.
    Msg(ServerMsg),
    /// The connection ended (never `Connecting` or `Ready`): every message
    /// that arrived before the end comes before it, and nothing after it.
    End(ConnState),
}

/// Errors from setting up a connection.
#[derive(Debug, thiserror::Error)]
pub enum UiError {
    /// No server is listening, even after starting one.
    #[error("could not connect to the Jetty server: {0}")]
    Connect(PlatformError),
    /// Starting the server failed.
    #[error("could not start the Jetty server: {0}")]
    StartServer(io::Error),
    /// The socket's owner is another user.
    #[error("the server socket belongs to another user")]
    UntrustedPeer,
    /// Setting up the connection threads or socket failed.
    #[error("connection setup failed: {0}")]
    Io(io::Error),
    /// Stopping an incompatible server failed.
    #[error("could not stop the old Jetty server: {0}")]
    StopServer(StopError),
}

impl From<io::Error> for UiError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// How often the reader wakes to check whether the connection was dropped.
const POLL: Duration = Duration::from_millis(100);

struct Shared {
    state: Mutex<ConnState>,
    stop: AtomicBool,
    /// The version `Welcome` was accepted at; 0 before.
    proto: AtomicU32,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn new() -> Self {
        Self {
            state: Mutex::new(ConnState::Connecting),
            stop: AtomicBool::new(false),
            proto: AtomicU32::new(0),
        }
    }

    /// Whether the connection can still carry messages.
    fn live(&self) -> bool {
        matches!(*lock(&self.state), ConnState::Connecting | ConnState::Ready)
    }

    fn proto(&self) -> Option<u32> {
        Some(self.proto.load(Ordering::SeqCst)).filter(|&p| p != 0)
    }

    /// Sets the state unless the connection already ended for a known
    /// reason (a later EOF must not turn `Closed` into `ServerGone`).
    fn end_with(&self, state: ConnState) {
        let mut cur = lock(&self.state);
        if matches!(*cur, ConnState::Connecting | ConnState::Ready) {
            *cur = state;
        }
    }
}

/// Connects the window, starting the server if needed: built by the
/// composition root (`apps/client`: [`connect_or_start_server`] with the
/// server's start), called on the window's background connect thread, never
/// on the UI thread.
pub type Connect = Arc<dyn Fn(ConnectRequest) -> Result<Connection, UiError> + Send + Sync>;

/// What the window asks a [`Connect`] for: what [`Connection::traced`] takes
/// besides the transport.
pub struct ConnectRequest {
    /// What `Attach` asks for.
    pub attach: AttachTo,
    /// The workspace's first launch, if the attach creates one.
    pub launch: Option<LaunchSpec>,
    /// This client's session variables.
    pub env: ClientEnv,
    /// Wakes the window after each message or state change.
    pub repaint: Box<dyn Fn() + Send>,
    /// The latency trace's arrival stamps.
    pub trace: Arc<FrameStamps>,
}

/// A live connection. Dropping it ends the connection.
pub struct Connection {
    /// Ends the transport; the threads hold its halves.
    close: Arc<dyn Close>,
    /// The server's process, pinned at connect; `None` when it could not be
    /// identified, or over another transport.
    server: Option<ServerProcess>,
    shared: Arc<Shared>,
    out: Sender<ClientMsg>,
    incoming: Receiver<Incoming>,
    repaint: Arc<Repaint>,
    /// What `Attach` asked for.
    attach: AttachTo,
}

impl Connection {
    /// The negotiated protocol version once `Welcome` was accepted; `None`
    /// before.
    #[must_use]
    pub fn proto(&self) -> Option<u32> {
        self.shared.proto()
    }

    /// What this connection's `Attach` asked for (after
    /// [`connect_or_start_server`] chose it).
    pub(crate) fn attach(&self) -> &AttachTo {
        &self.attach
    }

    /// [`Self::traced`] with no latency trace.
    ///
    /// # Errors
    /// A thread could not be started.
    #[cfg(test)]
    pub(crate) fn new<T: Transport>(
        transport: T,
        attach: AttachTo,
        launch: Option<LaunchSpec>,
        env: ClientEnv,
        repaint: Box<dyn Fn() + Send>,
    ) -> Result<Self, UiError> {
        Self::traced(
            transport,
            attach,
            launch,
            env,
            repaint,
            Arc::new(FrameStamps::new(false)),
        )
    }

    /// Starts the reader and writer threads. The reader runs the handshake:
    /// `Hello`, then `Attach { to: attach, launch, env }` (`launch` starts a
    /// workspace the attach creates; the app passes the default profile; `env`
    /// is this client's session variables), then it waits for `Welcome`.
    /// `repaint` runs after each message or state change (the app passes
    /// `ctx.request_repaint`). Messages sent before `Welcome` are queued and
    /// written after it.
    ///
    /// `Attach` goes right behind `Hello`, which only a client that speaks one
    /// version may do (the server reads `Attach` after it sent `Welcome`).
    /// ADR-0029's rule: a client that speaks more than one version sends
    /// nothing after `Hello` until `Welcome` arrives, since the negotiated
    /// version decides how later messages are encoded.
    ///
    /// The reader stamps each update's arrival in `trace` (the latency
    /// trace, see [`crate::latency`]).
    ///
    /// # Errors
    /// A thread could not be started.
    pub(crate) fn traced<T: Transport>(
        transport: T,
        attach: AttachTo,
        launch: Option<LaunchSpec>,
        env: ClientEnv,
        repaint: Box<dyn Fn() + Send>,
        trace: Arc<FrameStamps>,
    ) -> Result<Self, UiError> {
        let (rx, tx, close) = transport.split();
        let shared = Arc::new(Shared::new());
        let (out, out_rx) = unbounded::<ClientMsg>();
        let (in_tx, incoming) = unbounded::<Incoming>();
        // The reader hands the sending half over once the handshake succeeded; it drops it unsent when it did not.
        let (welcomed_tx, welcomed_rx) = bounded::<T::Tx>(1);
        let hello = ClientHello {
            client_version: env!("CARGO_PKG_VERSION").into(),
            attach: attach.clone(),
            launch,
            env,
        };
        let repaint = Arc::new(Repaint(Mutex::new(repaint)));
        {
            let s = Arc::clone(&shared);
            thread::Builder::new()
                .name("jetty-conn-write".into())
                .spawn(move || write_loop(&s, &welcomed_rx, &out_rx))?;
        }
        {
            let (c, s, r) = (
                Arc::clone(&close),
                Arc::clone(&shared),
                Arc::clone(&repaint),
            );
            let ends = Ends {
                rx,
                tx,
                close: c,
                welcomed: welcomed_tx,
            };
            thread::Builder::new()
                .name("jetty-conn-read".into())
                .spawn(move || read_loop(ends, &s, hello, &in_tx, &r, &trace))?;
        }
        Ok(Self {
            close,
            server: None,
            shared,
            out,
            incoming,
            repaint,
            attach,
        })
    }

    /// Replaces the callback run after each message or state change (a
    /// connection made before the window wakes the window once it exists),
    /// and runs it once for what already arrived.
    pub fn set_repaint(&self, repaint: Box<dyn Fn() + Send>) {
        *lock(&self.repaint.0) = repaint;
        self.repaint.call();
    }

    /// Whether messages, or the end, wait to be taken with [`Self::try_iter`].
    #[must_use]
    pub fn has_pending(&self) -> bool {
        !self.incoming.is_empty()
    }

    /// The current state, for a caller that only asks: an end shows here as
    /// soon as the reader met it, maybe before the messages that came first
    /// were taken. The window learns the end from [`Self::try_iter`] instead,
    /// after every message before it.
    pub fn state(&self) -> ConnState {
        lock(&self.shared.state).clone()
    }

    /// Queues `msg` for the server. Never blocks; unless the connection is
    /// connecting or ready the message is dropped.
    pub fn send(&self, msg: ClientMsg) {
        if self.shared.live() {
            let _ = self.out.send(msg);
        }
    }

    /// Stops the server this connection reached (used when it is an older,
    /// incompatible one): `SIGTERM`, then `SIGKILL` after `grace`. Returns
    /// once the process is gone. Blocks: call it off the UI thread.
    ///
    /// # Errors
    /// See [`StopError`].
    pub fn stop_server(&self, grace: Duration) -> Result<(), StopError> {
        self.server
            .as_ref()
            .ok_or(StopError::Unsupported)?
            .stop(grace)
    }

    /// This connection with `server` as its server's process: what
    /// [`Self::stop_server`] stops.
    pub(crate) fn with_server(mut self, server: Option<ServerProcess>) -> Self {
        self.server = server;
        self
    }

    /// What arrived since the last call, without waiting: the server's
    /// messages in order, then, once and last, [`Incoming::End`]. The
    /// handshake's answer, `WindowClosed` and `HandedOff` are not passed on
    /// as messages: they are the end's state, or `Ready` ([`Self::state`]).
    pub fn try_iter(&self) -> impl Iterator<Item = Incoming> + '_ {
        self.incoming.try_iter()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.close.close();
        // The writer ends when `out` is dropped with this struct.
    }
}

/// The repaint callback, shared by the reader and writer threads.
struct Repaint(Mutex<Box<dyn Fn() + Send>>);

impl Repaint {
    fn call(&self) {
        (lock(&self.0))();
    }
}

/// What the reader does after handling one message.
enum Next {
    Continue,
    Stop,
}

/// What the reader thread starts with: the transport's two halves, what
/// ends it, and where the sending half goes once the handshake succeeded.
struct Ends<R, S> {
    rx: R,
    tx: S,
    close: Arc<dyn Close>,
    welcomed: Sender<S>,
}

/// Runs the handshake, then (once welcomed, after handing the sending half
/// to the writer) reads until the connection ends, however it ends; then
/// closes the transport: the writer stops, and nothing is sent to a dead
/// connection. A handshake that failed drops the sending half unsent, which
/// ends a writer still waiting for it.
fn read_loop<R: RecvHalf, S: SendHalf>(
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
fn handshake<R: RecvHalf, S: SendHalf>(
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
fn end(shared: &Shared, incoming: &Sender<Incoming>, state: ConnState) {
    shared.end_with(state);
    let state = lock(&shared.state).clone();
    // A window gone takes nothing more.
    let _ = incoming.send(Incoming::End(state));
}

/// Applies one server message after the handshake: validation,
/// `WindowClosed` and `HandedOff` (the end), or delivery to the UI.
fn handle(msg: ServerMsg, shared: &Shared, incoming: &Sender<Incoming>) -> Next {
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
fn write_loop<S: SendHalf>(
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

/// The test end of [`Connection::pair`]: plays the server's reader and
/// writer threads. Clones share the same ends.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct Peer {
    shared: Arc<Shared>,
    to_window: Sender<Incoming>,
    from_window: Receiver<ClientMsg>,
    repaint: Arc<Repaint>,
}

#[cfg(test)]
impl Peer {
    /// The server sends `msg`: handled as the reader handles a message after
    /// the handshake (checked; `WindowClosed` and `HandedOff` end the
    /// connection; the rest wait for the window's `drain`). Once the
    /// connection ended it is dropped, as the reader has stopped.
    pub(crate) fn deliver(&self, msg: ServerMsg) {
        // The reader stops at the end: nothing after it reaches the window.
        if !self.shared.live() {
            return;
        }
        let _ = handle(msg, &self.shared, &self.to_window);
        self.repaint.call();
    }

    /// The server welcomed the window at protocol `proto`; a connection
    /// that already ended stays ended.
    pub(crate) fn ready(&self, proto: u32) {
        {
            let mut state = lock(&self.shared.state);
            if *state != ConnState::Connecting {
                return;
            }
            self.shared.proto.store(proto, Ordering::SeqCst);
            *state = ConnState::Ready;
        }
        self.repaint.call();
    }

    /// The connection ends as `state`, as the reader ends it: the state,
    /// then [`Incoming::End`] behind what was delivered before. A connection
    /// that already ended stays as it ended, with its one end.
    pub(crate) fn end(&self, state: ConnState) {
        if !self.shared.live() {
            return;
        }
        end(&self.shared, &self.to_window, state);
        self.repaint.call();
    }

    /// What the window sent since the last call, in order.
    pub(crate) fn sent(&self) -> Vec<ClientMsg> {
        self.from_window.try_iter().collect()
    }
}

#[cfg(test)]
impl Close for Peer {
    fn close(&self) {}
}

#[cfg(test)]
impl Connection {
    /// A connection over an in-memory pair, connecting (call
    /// [`Peer::ready`]), with no thread and no wait: the window's side is
    /// this `Connection`, the server's is the [`Peer`].
    pub(crate) fn pair() -> (Self, Peer) {
        let (out, from_window) = unbounded();
        let (to_window, incoming) = unbounded();
        let shared = Arc::new(Shared::new());
        let repaint: Arc<Repaint> = Arc::new(Repaint(Mutex::new(Box::new(|| {}))));
        let peer = Peer {
            shared: Arc::clone(&shared),
            to_window,
            from_window,
            repaint: Arc::clone(&repaint),
        };
        let conn = Self {
            close: Arc::new(peer.clone()),
            server: None,
            shared,
            out,
            incoming,
            repaint,
            attach: AttachTo::Default,
        };
        (conn, peer)
    }

    /// The test end of a connection made by [`Self::pair`]; `None` for one
    /// over a real transport.
    pub(crate) fn peer(&self) -> Option<Peer> {
        (&*self.close as &dyn std::any::Any)
            .downcast_ref::<Peer>()
            .cloned()
    }
}

#[cfg(test)]
mod tests;
