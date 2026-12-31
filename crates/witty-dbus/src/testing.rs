//! An in-process message bus for tests (feature `testing`).
//!
//! [`FakeBus`] speaks the real protocol over socket pairs: SASL EXTERNAL, `Hello`, and then binary messages, so a
//! [`Connection`] from [`FakeBus::connect`] runs the production code path end to end. It routes between its
//! clients, answers the bus methods tests need, and logs every message it handles.
//!
//! Differences from a real bus, on purpose:
//! - Every broadcast signal goes to every client past `Hello` except its sender. Match rules are
//!   recorded (`AddMatch` and `RemoveMatch` are logged and answered) but not applied, so a client's local
//!   filter is what tests exercise.
//! - `RequestName` never queues: a name owned by another client is `Exists`.
//!
//! As a real bus does, it answers a call whose recipient disconnects without replying with
//! `org.freedesktop.DBus.Error.NoReply`, so the caller does not wait for its timeout.
//! - The uid in SASL is not checked.
//!
//! Setup failures (no socket pair, no thread, a failed handshake) panic: they mean the test environment is broken.
#![allow(clippy::expect_used)]

mod methods;
mod routing;
mod serve;

use serve::serve;
#[cfg(test)]
pub(crate) use serve::{accept_sasl, read_message};

use std::collections::HashMap;
use std::io::Write;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::atomic::AtomicU32;
use std::sync::{Arc, Mutex};
use std::thread;

use crate::sync::lock;
use crate::wire::Encoder;
use crate::{
    Connection, DbusError, Message, Reply, RequestNameReply, Signature, Value, request_name,
};

/// The uid fake clients authenticate as; the fake bus does not check it.
const FAKE_UID: u32 = 1000;
/// The GUID the fake bus reports after authentication.
const GUID: &str = "0123456789abcdef0123456789abcdef";

#[derive(Debug)]
struct Client {
    /// A name is assigned before the `Hello` reply. No broadcast may overtake that reply.
    accepts_broadcasts: bool,
    writer: Arc<Mutex<UnixStream>>,
    /// A clone used to shut the client's socket down when the bus is dropped.
    control: UnixStream,
}

#[derive(Debug, Default)]
struct BusState {
    /// By unique name.
    clients: HashMap<String, Client>,
    /// Well-known name → owner's unique name.
    names: HashMap<String, String>,
    log: Vec<Message>,
    next_client: u32,
    refuse_next_match: bool,
    /// Names `ListActivatableNames` reports after the bus's own.
    activatable: Vec<String>,
    /// What `GetConnectionUnixProcessID` answers instead of this process's pid.
    connection_pid: Option<u32>,
    /// Calls routed to a client and not yet answered: (caller's unique name, the call's serial) → the recipient's
    /// unique name.
    pending: HashMap<(String, u32), String>,
}

#[derive(Debug)]
struct BusInner {
    state: Mutex<BusState>,
    serial: AtomicU32,
}

/// An in-process bus. Dropping it closes every client's socket, as a bus going away would.
#[derive(Debug)]
pub struct FakeBus {
    inner: Arc<BusInner>,
}

impl Default for FakeBus {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBus {
    /// A bus with no clients.
    pub fn new() -> Self {
        Self {
            inner: Arc::new(BusInner {
                state: Mutex::new(BusState::default()),
                serial: AtomicU32::new(1),
            }),
        }
    }

    /// A new client connection, through [`Connection::over`] (SASL, `Hello`, the reader and dispatch threads).
    ///
    /// # Panics
    /// When the socket pair, the bus thread or the handshake fails.
    pub fn connect(&self) -> Connection {
        let (client, server) = UnixStream::pair().expect("a socket pair");
        let inner = Arc::clone(&self.inner);
        thread::Builder::new()
            .name("dbus-fake".into())
            .spawn(move || serve(&inner, server))
            .expect("a fake bus thread");
        Connection::over(client, FAKE_UID).expect("the fake bus handshake")
    }

    /// A new client that owns the well-known `name`: tests answer calls to it with closures
    /// ([`FakePeer::handle`]) and emit signals from it.
    ///
    /// # Panics
    /// When connecting fails or another client owns `name`.
    pub fn peer(&self, name: &str) -> FakePeer {
        let conn = self.connect();
        let reply = request_name(&conn, name).expect("RequestName on the fake bus");
        assert_eq!(
            reply,
            RequestNameReply::PrimaryOwner,
            "the fake peer's name {name} is taken"
        );
        FakePeer {
            conn,
            name: name.to_owned(),
        }
    }

    /// Every message the bus has handled, in order: what clients sent (with `sender` filled in) and what the bus
    /// itself sent.
    pub fn log(&self) -> Vec<Message> {
        lock(&self.inner.state).log.clone()
    }

    /// Refuses the next `AddMatch` call only, simulating a transient subscription failure.
    pub fn refuse_next_match(&self) {
        lock(&self.inner.state).refuse_next_match = true;
    }

    /// Sets the names `ListActivatableNames` reports after `org.freedesktop.DBus` (which a real bus always lists).
    /// The fake never starts anything: an activatable name stays unowned until a client requests it.
    pub fn set_activatable(&self, names: &[&str]) {
        lock(&self.inner.state).activatable = names.iter().map(|&n| n.to_owned()).collect();
    }

    /// Makes `GetConnectionUnixProcessID` answer `pid`, as a bus in another pid namespace would, instead of this
    /// process's pid.
    pub fn set_connection_pid(&self, pid: u32) {
        lock(&self.inner.state).connection_pid = Some(pid);
    }

    /// Writes `bytes` as they are to the client `to` (a unique or owned well-known name), for tests of how a
    /// connection treats frames a real bus would not send.
    ///
    /// # Panics
    /// When `to` is unknown or the write fails.
    pub fn send_raw(&self, to: &str, bytes: &[u8]) {
        let writer = self.inner.writer_for(to).expect("a known client");
        lock(&writer).write_all(bytes).expect("a raw write");
    }
}

impl Drop for FakeBus {
    fn drop(&mut self) {
        let state = lock(&self.inner.state);
        for client in state.clients.values() {
            // Already closed by the client: nothing to do.
            let _ = client.control.shutdown(Shutdown::Both);
        }
    }
}

/// A [`FakeBus`] client owning a well-known name.
#[derive(Debug)]
pub struct FakePeer {
    conn: Connection,
    name: String,
}

impl FakePeer {
    /// The peer's connection (to send replies, make calls, or [`Connection::close`] it).
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// The well-known name the peer owns.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Answers calls to `path` with `handler` (on the peer's dispatch thread).
    ///
    /// # Panics
    /// When `path` is invalid or already handled.
    pub fn handle(&self, path: &str, handler: impl FnMut(&Message) -> Reply + Send + 'static) {
        self.conn
            .export(path, Box::new(handler))
            .expect("a free, valid object path");
    }

    /// Emits a signal from the peer.
    ///
    /// # Errors
    /// What [`Connection::emit`] returns.
    pub fn emit(
        &self,
        path: &str,
        interface: &str,
        member: &str,
        sig: &str,
        body: Vec<Value>,
    ) -> Result<(), DbusError> {
        self.conn.emit(path, interface, member, sig, body)
    }
}

/// [`encode_body`](crate::encode_body) marshalled big-endian, so tests can build what a big-endian peer sends
/// (the decoder reads both byte orders; the encoder only writes little-endian).
///
/// # Errors
/// As [`encode_body`](crate::encode_body).
pub fn encode_body_big_endian(
    values: &[Value],
    sig: &Signature,
    out: &mut Vec<u8>,
) -> Result<(), DbusError> {
    let types = sig.types()?;
    if types.len() != values.len() {
        return Err(DbusError::TypeMismatch(sig.as_str().to_owned()));
    }
    let base = out.len();
    let mut encoder = Encoder::big_endian(out, base);
    for (t, v) in types.iter().zip(values) {
        encoder.value(t, v)?;
    }
    Ok(())
}
