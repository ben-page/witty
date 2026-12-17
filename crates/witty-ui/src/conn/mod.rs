//! The client's connection to the server: a state machine over a
//! `Transport`, so it can be tested without a socket.
//!
//! # Threads and the send path
//!
//! A [`Connection`] runs two threads (`threads`). The reader first runs the
//! handshake ([`client_handshake`]: `Hello`, the server's `Welcome`, then
//! `Attach` only if the `Welcome` is accepted), then blocks on the transport for each message (no timeout, no
//! polling), validates it, queues it for the UI and calls the repaint callback. Dropping the [`Connection`] closes
//! the transport, which is what wakes a blocked reader. The writer drains an unbounded queue of
//! outgoing messages once the handshake succeeded, so what a window queued
//! before `Welcome` follows `Attach`, in order. [`Connection::send`] only
//! pushes onto that queue, so the UI thread never waits for the socket, even
//! when the server is slow to read. The cost is that a stalled server lets the
//! queue grow; input is small and the server is the user's own process, so
//! this is accepted over dropping keystrokes.
//!
//! Each thread owns one half of the `Transport`: the reader the receiving
//! half (and the sending half for the handshake), the writer the sending half
//! once the handshake succeeded. So a send goes out while the reader is
//! blocked waiting, with no lock between them.
//!
//! # The flush
//!
//! The writer's queue carries messages and flush markers (`Out`).
//! [`Connection::flush`] queues a marker and waits, up to its bound, for the
//! writer to reach it: once it does, every message queued before it is
//! written. A closing window flushes after its `Detach`, so its last messages
//! reach the socket before the process exits (#127). A writer that is gone
//! (the connection ended, or its handshake failed) drops the markers with its
//! queue, so a flush over a connection whose writer is gone is `false` at
//! once; a pair never had a writer to wait for, and its flush is `true` at
//! once.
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
//! # The server's exit
//!
//! A server that decided to exit sends `Exiting` to every window before it
//! closes any (#85). The reader keeps it as the connection's flag and hands
//! the window nothing: [`Connection::server_exiting`]. A window closed after
//! it opens none of its queued launches.
//!
//! # One type, any transport
//!
//! [`Connection`] names no transport: its threads are generic over the one
//! they are started with, and the handle keeps only what it calls itself:
//! what closes the transport, and the server's pinned process. So the
//! window holds a connection of one type, and a test (or the benches'
//! headless window) holds the same type over an in-memory pair
//! (`Connection::pair`, no thread): the window's `send`, `drain` and
//! `handle` run as they do over the socket.
//!
//! The window never connects itself: the composition root gives it a
//! [`Connect`] (in `apps/client`, [`connect_or_start_server`] with the
//! server's start).
//!
//! # Modules
//!
//! This module holds the state and [`Connection`]; `threads` its reader and
//! writer (the wire-enum lint above covers them too); `transport` the
//! transport and its socket implementation; `server_process` the server's
//! pinned process and how it is stopped; `connect` the connect (and start)
//! at the socket path, with the request that asks for it (`Connect`,
//! `ConnectRequest`, `ServerStart`); `shared` the methods of the state the threads
//! and the handle share; `peer` the test end of a connection (for tests and the
//! benches' headless window); `error` [`UiError`], the errors of setting one up.
//!
//! [`client_handshake`]: witty_protocol::handshake::client_handshake
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

mod connect;
mod error;
mod peer;
mod server_process;
mod shared;
mod threads;
mod transport;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use witty_protocol::handshake::ClientHello;
use witty_protocol::{AttachTo, ClientEnv, ClientMsg, LaunchSpec, ServerMsg};

use crate::latency::FrameStamps;

#[doc(hidden)]
pub use connect::connect_or_start_at;
pub use connect::over_socket;
pub use connect::{AWAIT_SERVER, Connect, ConnectRequest, ServerStart, connect_or_start_server};
pub use error::UiError;
pub use peer::Peer;
pub(crate) use server_process::STOP_GRACE;
use server_process::ServerProcess;
pub use server_process::StopError;
use shared::lock;
use threads::{Ends, Out, read_loop, write_loop};
pub(crate) use transport::{Close, SocketTransport, Transport};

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
        /// [`witty_protocol::PROTO_VERSION`] means an older server, which the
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

struct Shared {
    state: Mutex<ConnState>,
    stop: AtomicBool,
    /// The version `Welcome` was accepted at; 0 before.
    proto: AtomicU32,
    /// The server said it exits (`ServerMsg::Exiting`); set by the reader, never cleared.
    exiting: AtomicBool,
}

/// A live connection. Dropping it ends the connection.
pub struct Connection {
    /// Ends the transport; the threads hold its halves.
    close: Arc<dyn Close>,
    /// The server's process, pinned at connect; `None` when it could not be
    /// identified, or over another transport.
    server: Option<ServerProcess>,
    /// The server's pid, as pinned at connect (a test sets it without a process).
    server_pid: Option<u32>,
    shared: Arc<Shared>,
    /// The writer's queue: messages and flush markers.
    out: Sender<Out>,
    /// Whether a writer thread drains `out`; a pair's queue is read by its
    /// [`Peer`], so a flush has nothing to wait for.
    writer: bool,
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

    /// Whether the server said it exits (`ServerMsg::Exiting`, sent at its exit decision before it closes any
    /// window). The reader keeps it as this flag; the window never sees the message. A window closed after it opens
    /// none of its queued launches (#85).
    #[must_use]
    pub fn server_exiting(&self) -> bool {
        self.shared.exiting.load(Ordering::SeqCst)
    }

    /// What this connection's `Attach` asked for (after
    /// [`connect_or_start_server`] chose it): what a retry asks for again.
    ///
    /// Public for `tests/e2e`, which retries as the window does; not API.
    #[doc(hidden)]
    #[must_use]
    pub fn attach(&self) -> &AttachTo {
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
    /// `Hello`, waits for `Welcome`, then `Attach { to: attach, launch, env }`
    /// (`launch` starts a workspace the attach creates; the app passes the
    /// default profile; `env` is this client's session variables).
    /// `repaint` runs after each message or state change (the app passes
    /// `ctx.request_repaint`). Messages sent before `Welcome` are queued and
    /// written after it.
    ///
    /// `Attach` follows only a `Welcome` this client accepts, so a server that
    /// cannot serve it never acts on an `Attach` (ADR-0029: nothing follows
    /// `Hello` until `Welcome` arrives, since the negotiated version decides
    /// how later messages are encoded).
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
        let (out, out_rx) = unbounded::<Out>();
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
                .name("witty-conn-write".into())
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
                .name("witty-conn-read".into())
                .spawn(move || read_loop(ends, &s, hello, &in_tx, &r, &trace))?;
        }
        Ok(Self {
            close,
            server: None,
            server_pid: None,
            shared,
            out,
            writer: true,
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

    /// The current state, for a caller that only asks. An end shows here
    /// only once its [`Incoming::End`] is queued (both change under one
    /// lock), so a caller that sees an end finds it in [`Self::try_iter`],
    /// after every message before it. The window learns the end from
    /// [`Self::try_iter`] itself.
    pub fn state(&self) -> ConnState {
        lock(&self.shared.state).clone()
    }

    /// Queues `msg` for the server. Never blocks; unless the connection is
    /// connecting or ready the message is dropped. Returns whether it was
    /// queued.
    pub fn send(&self, msg: ClientMsg) -> bool {
        self.shared.live() && self.out.send(Out::Msg(msg)).is_ok()
    }

    /// Waits, up to `bound`, until every message queued before the call is
    /// written: `true` once it is. `false` when `bound` passes first, or at
    /// once when the writer is gone (the connection ended, or its handshake
    /// failed): the marker's sender drops with the writer's queue. A pair
    /// ([`Self::pair`]) has no writer, and its flush is `true` at once.
    /// Blocks: the window calls it only as it exits, after its last frame.
    pub(crate) fn flush(&self, bound: Duration) -> bool {
        if !self.writer {
            return true;
        }
        let (done_tx, done) = bounded(1);
        if self.out.send(Out::Flush(done_tx)).is_err() {
            return false;
        }
        done.recv_timeout(bound).is_ok()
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
        self.server_pid = server.as_ref().map(|s| s.pid);
        self.server = server;
        self
    }

    /// The pid of the process that served the socket when it was connected (its peer credentials); `None` when it
    /// could not be identified. A window relaunched by an upgrade, connected before the new server took the
    /// socket over, names the older server here, which has exited.
    pub(crate) fn server_pid(&self) -> Option<u32> {
        self.server_pid
    }

    /// A test connection whose server is a process that has already ended, so stopping it succeeds at once.
    #[cfg(test)]
    pub(crate) fn with_stoppable_server_for_test(self) -> Self {
        let mut child = std::process::Command::new("true")
            .spawn()
            .expect("spawn true");
        let process = ServerProcess::open(child.id()).expect("pidfd");
        child.wait().expect("reap");
        self.with_server(Some(process))
    }

    /// A ready test connection.
    #[cfg(test)]
    pub(crate) fn pair_for_test() -> Self {
        let (conn, peer) = Self::pair();
        peer.ready(witty_protocol::PROTO_VERSION);
        conn
    }

    /// Makes a test connection one that attached `attach`, as a connect that was asked for it returns.
    #[cfg(test)]
    pub(crate) fn set_attach(&mut self, attach: AttachTo) {
        self.attach = attach;
    }

    /// Gives a test connection a server pid, with no process behind it.
    #[cfg(test)]
    pub(crate) fn set_server_pid(&mut self, pid: u32) {
        self.server_pid = Some(pid);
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
        // Wakes the reader, which blocks on the transport with no timeout.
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

#[cfg(test)]
mod tests;
