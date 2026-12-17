//! The keeper's connections: the accept thread, and per connection a reader that decodes what the peer sends and
//! checks its role, and a writer that does all writes to the socket. They talk to the main thread
//! ([`Keeper`](crate::Keeper)) only through [`Event`]s and each connection's [`Link`].

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use witty_platform::{
    SeqListener, SeqStream, own_euid, recv_with_fds, send_with_fds, wait_readable,
};
use witty_protocol::keeper::{
    FromKeeper, KEEPER_MAX_FDS, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
    negotiate,
};

use crate::allows;

/// How long a new connection has to say `Hello`.
pub const HELLO_WAIT: Duration = Duration::from_secs(2);
/// The pause after a failed `accept` (out of descriptors, say) before the next.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// One message to send, with the descriptors that travel beside it (closed here once sent).
#[derive(Debug)]
pub struct Out {
    /// The message.
    pub msg: FromKeeper,
    /// The descriptors sent beside it.
    pub fds: Vec<OwnedFd>,
}

impl Out {
    /// A message without descriptors.
    #[must_use]
    pub fn plain(msg: FromKeeper) -> Self {
        Self {
            msg,
            fds: Vec::new(),
        }
    }
}

/// The main thread's end of a connection's writer: sending on `out` queues a message; `flushed` disconnects once
/// the writer has stopped.
#[derive(Debug)]
pub struct Link {
    /// The writer's queue.
    pub out: Sender<Out>,
    /// Disconnects once the writer has stopped.
    pub flushed: Receiver<()>,
}

/// What a connection's reader (or the accept thread) tells the main thread.
#[derive(Debug)]
pub enum Event {
    /// The accept thread took connection `conn`, from process `pid`. Sent before any other event of the connection;
    /// `Gone` follows once it ends, whatever happens before.
    Accepted {
        /// The connection.
        conn: u64,
        /// Its process.
        pid: u32,
    },
    /// The connection said `Hello` in a version the keeper speaks. The main thread answers `verdict` (`false`:
    /// the reader closes the connection) and, when it accepts, keeps `link` and sends `Welcome { proto }`.
    Hello {
        /// The connection.
        conn: u64,
        /// The version the connection speaks: the lower of the peer's and the keeper's.
        proto: u32,
        /// Who it speaks as.
        role: Role,
        /// Its process.
        pid: u32,
        /// Its writer.
        link: Link,
        /// Where the main thread answers.
        verdict: Sender<bool>,
    },
    /// A message the connection's role allows, with its descriptors.
    Msg {
        /// The connection.
        conn: u64,
        /// The message.
        msg: ToKeeper,
        /// Its descriptors.
        fds: Vec<OwnedFd>,
    },
    /// The connection is closed (welcomed or not), after every message it sent.
    Gone {
        /// The connection.
        conn: u64,
    },
}

/// Accepts connections for good: each from our own user gets its reader and writer threads.
pub fn accept_loop(listener: &SeqListener, events: &Sender<Event>) {
    let euid = own_euid();
    let mut next = 0u64;
    loop {
        let stream = match listener.accept() {
            Ok(stream) => stream,
            Err(e) => {
                tracing::warn!(error = %e, "accept failed");
                thread::sleep(ACCEPT_RETRY);
                continue;
            }
        };
        match stream.peer_uid() {
            Ok(uid) if uid == euid => {}
            Ok(uid) => {
                tracing::warn!(uid, "refused a connection from another user");
                continue;
            }
            Err(e) => {
                tracing::warn!(error = %e, "refused a connection whose user is unknown");
                continue;
            }
        }
        let pid = match stream.peer_pid() {
            Ok(pid) => pid,
            Err(e) => {
                tracing::warn!(error = %e, "refused a connection whose process is unknown");
                continue;
            }
        };
        next += 1;
        // Before any event of the connection's reader. It also restarts the idle grace, so a keeper never exits
        // under a connection still saying `Hello`.
        let _ = events.send(Event::Accepted { conn: next, pid });
        if let Err(e) = start_connection(next, stream, pid, events.clone()) {
            tracing::warn!(conn = next, error = %e, "no threads for a connection");
            let _ = events.send(Event::Gone { conn: next });
        }
    }
}

/// Starts connection `conn`'s writer, then its reader.
fn start_connection(
    conn: u64,
    stream: SeqStream,
    pid: u32,
    events: Sender<Event>,
) -> std::io::Result<()> {
    let stream = Arc::new(stream);
    let (out_tx, out_rx) = unbounded();
    let (flushed_tx, flushed_rx) = bounded(0);
    let writes = Arc::clone(&stream);
    thread::Builder::new()
        .name(format!("witty-keeper-write-{conn}"))
        .spawn(move || write_loop(&writes, &out_rx, flushed_tx))?;
    let link = Link {
        out: out_tx,
        flushed: flushed_rx,
    };
    thread::Builder::new()
        .name(format!("witty-keeper-read-{conn}"))
        .spawn(move || read_loop(conn, &stream, pid, link, &events))?;
    Ok(())
}

/// Sends every queued message until the last sender is dropped or a send fails. A failed send shuts the
/// connection down, so its reader ends too and the main thread hears `Gone`: a connection never lives on with
/// what it should have been sent silently dropped. `_flushed` drops on return.
#[allow(clippy::needless_pass_by_value)] // owned so that it drops when the writer stops
fn write_loop(stream: &SeqStream, out: &Receiver<Out>, _flushed: Sender<()>) {
    for Out { msg, fds } in out {
        let bytes = match encode(&msg) {
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::error!(error = %e, msg = msg.name(), "a message to send cannot be encoded");
                continue;
            }
        };
        let borrowed: Vec<BorrowedFd<'_>> = fds.iter().map(AsFd::as_fd).collect();
        if let Err(e) = send_with_fds(stream, &bytes, &borrowed) {
            tracing::debug!(error = %e, "a send failed; closing the connection");
            // A peer that is gone has nothing left to shut down.
            let _ = stream.shutdown(std::net::Shutdown::Both);
            return;
        }
    }
}

/// Reads connection `conn` (from process `pid`): the `Hello` within [`HELLO_WAIT`], then each message its role
/// allows, until it closes, a receive fails, or it breaks a rule (a first message that is not a `Hello`, or a
/// message its role may not send). A packet that cannot be read is skipped. The main thread hears `Gone` once the
/// connection ends, however it ends.
fn read_loop(conn: u64, stream: &SeqStream, pid: u32, link: Link, events: &Sender<Event>) {
    read_conn(conn, stream, pid, link, events);
    let _ = events.send(Event::Gone { conn });
}

/// [`read_loop`] until the connection ends, but for its `Gone`.
fn read_conn(conn: u64, stream: &SeqStream, pid: u32, link: Link, events: &Sender<Event>) {
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let Some((proto, role)) = read_hello(conn, stream, pid, &link, &mut buf) else {
        return;
    };
    let (verdict_tx, verdict_rx) = bounded(1);
    let hello = Event::Hello {
        conn,
        proto,
        role,
        pid,
        link,
        verdict: verdict_tx,
    };
    if events.send(hello).is_err() || verdict_rx.recv() != Ok(true) {
        return;
    }
    loop {
        match read_msg(stream, &mut buf) {
            Ok(Read::Msg(msg, fds)) => {
                if !allows(role, &msg) {
                    tracing::warn!(
                        conn,
                        pid,
                        ?role,
                        msg = msg.name(),
                        "a message this role may not send; closing"
                    );
                    break;
                }
                if events.send(Event::Msg { conn, msg, fds }).is_err() {
                    break;
                }
            }
            Ok(Read::Skipped(why)) => {
                tracing::warn!(conn, pid, why, "skipped a packet that cannot be read");
            }
            Ok(Read::Closed) => break,
            Err(e) => {
                tracing::warn!(conn, pid, error = %e, "closing");
                break;
            }
        }
    }
}

/// Reads connection `conn`'s `Hello` within [`HELLO_WAIT`], skipping packets that cannot be read: the version
/// the connection speaks and its role. `None` when the connection is to close: no `Hello` in time, the peer
/// closed or a receive failed, the first message is another, or the `Hello` names version 0 (answered
/// `Refused`).
fn read_hello(
    conn: u64,
    stream: &SeqStream,
    pid: u32,
    link: &Link,
    buf: &mut [u8],
) -> Option<(u32, Role)> {
    let deadline = Instant::now() + HELLO_WAIT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match wait_readable(stream, Some(left)) {
            Ok(true) => {}
            Ok(false) => {
                tracing::info!(conn, pid, "no hello in time; closing");
                return None;
            }
            Err(e) => {
                tracing::warn!(conn, pid, error = %e, "closing");
                return None;
            }
        }
        match read_msg(stream, buf) {
            Ok(Read::Msg(ToKeeper::Hello { proto, role }, _)) => {
                if let Some(spoken) = negotiate(proto) {
                    return Some((spoken, role));
                }
                tracing::info!(
                    conn,
                    pid,
                    proto,
                    "refused a hello in no version the keeper speaks"
                );
                let _ = link.out.send(Out::plain(FromKeeper::Refused {
                    keeper_proto: KEEPER_PROTO,
                }));
                return None;
            }
            Ok(Read::Msg(msg, _)) => {
                tracing::warn!(
                    conn,
                    pid,
                    msg = msg.name(),
                    "the first message was not a hello; closing"
                );
                return None;
            }
            Ok(Read::Skipped(why)) => {
                tracing::warn!(conn, pid, why, "skipped a packet that cannot be read");
            }
            Ok(Read::Closed) => return None,
            Err(e) => {
                tracing::warn!(conn, pid, error = %e, "closing");
                return None;
            }
        }
    }
}

/// What one receive on a connection came to.
#[derive(Debug)]
enum Read {
    /// A message and its descriptors.
    Msg(ToKeeper, Vec<OwnedFd>),
    /// A packet that is not one message the keeper knows, or that carries another number of descriptors than its
    /// message says (or more than any message does): skipped, its descriptors closed.
    Skipped(String),
    /// The peer has closed.
    Closed,
}

/// Receives one packet and reads it.
///
/// # Errors
/// The receive failed: the connection cannot go on.
fn read_msg(stream: &SeqStream, buf: &mut [u8]) -> io::Result<Read> {
    let (n, fds) = match recv_with_fds(stream, buf, KEEPER_MAX_FDS) {
        Ok(got) => got,
        // The packet was too long or carried too many descriptors: it is consumed, and its descriptors closed.
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            return Ok(Read::Skipped(e.to_string()));
        }
        Err(e) => return Err(e),
    };
    if n == 0 && fds.is_empty() {
        return Ok(Read::Closed);
    }
    let msg: ToKeeper = match decode(&buf[..n]) {
        Ok(msg) => msg,
        Err(e) => return Ok(Read::Skipped(e.to_string())),
    };
    if fds.len() != msg.fd_count() {
        return Ok(Read::Skipped(format!(
            "a message carried {} descriptors, not {}",
            fds.len(),
            msg.fd_count()
        )));
    }
    Ok(Read::Msg(msg, fds))
}

#[cfg(test)]
mod tests;
