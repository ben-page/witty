//! The keeper's connections: the accept thread, and per connection a reader that decodes what the peer sends and
//! checks its role, and a writer that does all writes to the socket. They talk to the main thread
//! ([`Keeper`](crate::Keeper)) only through [`Event`]s and each connection's [`Link`].

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, bail};
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use jetty_platform::{
    SeqListener, SeqStream, own_euid, recv_with_fds, send_with_fds, wait_readable,
};
use jetty_protocol::keeper::{
    FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
};

use crate::allows;

/// How long a new connection has to say `Hello`.
pub const HELLO_WAIT: Duration = Duration::from_secs(2);
/// The pause after a failed `accept` (out of descriptors, say) before the next.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);
/// The most descriptors any message to the keeper carries (`Register`'s two).
const MAX_FDS: usize = 2;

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
    /// The accept thread took a connection.
    Accepted,
    /// The connection said `Hello` in our protocol. The main thread answers `verdict` (`false`: the reader closes
    /// the connection) and, when it accepts, keeps `link` and sends `Welcome`.
    Hello {
        /// The connection.
        conn: u64,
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
    /// The connection is closed.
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
        if let Err(e) = start_connection(next, stream, pid, events.clone()) {
            tracing::warn!(conn = next, error = %e, "no threads for a connection");
        }
        // Restarts the idle grace, so a keeper never exits under a connection still saying `Hello`.
        let _ = events.send(Event::Accepted);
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
        .name(format!("jetty-keeper-write-{conn}"))
        .spawn(move || write_loop(&writes, &out_rx, flushed_tx))?;
    let link = Link {
        out: out_tx,
        flushed: flushed_rx,
    };
    thread::Builder::new()
        .name(format!("jetty-keeper-read-{conn}"))
        .spawn(move || read_loop(conn, &stream, pid, link, &events))?;
    Ok(())
}

/// Sends every queued message until the last sender is dropped or the peer is gone. `_flushed` drops on return.
#[allow(clippy::needless_pass_by_value)] // owned so that it drops when the writer stops
fn write_loop(stream: &SeqStream, out: &Receiver<Out>, _flushed: Sender<()>) {
    for Out { msg, fds } in out {
        let bytes = match encode(&msg) {
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::error!(error = %e, ?msg, "a message to send cannot be encoded");
                continue;
            }
        };
        let borrowed: Vec<BorrowedFd<'_>> = fds.iter().map(AsFd::as_fd).collect();
        if let Err(e) = send_with_fds(stream, &bytes, &borrowed) {
            tracing::debug!(error = %e, "the peer is gone");
            return;
        }
    }
}

/// Reads connection `conn` (from process `pid`): the `Hello` within [`HELLO_WAIT`], then each message its role
/// allows, until it closes or breaks a rule.
fn read_loop(conn: u64, stream: &SeqStream, pid: u32, link: Link, events: &Sender<Event>) {
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    match wait_readable(stream, Some(HELLO_WAIT)) {
        Ok(true) => {}
        Ok(false) => {
            tracing::info!(conn, pid, "no hello in time; closing");
            return;
        }
        Err(e) => {
            tracing::warn!(conn, pid, error = %e, "closing");
            return;
        }
    }
    let role = match read_msg(stream, &mut buf) {
        Ok(Some((ToKeeper::Hello { proto, role }, _))) if proto == KEEPER_PROTO => role,
        Ok(Some((ToKeeper::Hello { proto, .. }, _))) => {
            tracing::info!(conn, pid, proto, "refused a hello in another protocol");
            let _ = link.out.send(Out::plain(FromKeeper::Refused {
                keeper_proto: KEEPER_PROTO,
            }));
            return;
        }
        Ok(Some((msg, _))) => {
            tracing::warn!(
                conn,
                pid,
                ?msg,
                "the first message was not a hello; closing"
            );
            return;
        }
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(conn, pid, error = %e, "closing");
            return;
        }
    };
    let (verdict_tx, verdict_rx) = bounded(1);
    let hello = Event::Hello {
        conn,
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
            Ok(Some((msg, fds))) => {
                if !allows(role, &msg) {
                    tracing::warn!(
                        conn,
                        pid,
                        ?role,
                        ?msg,
                        "a message this role may not send; closing"
                    );
                    break;
                }
                if events.send(Event::Msg { conn, msg, fds }).is_err() {
                    break;
                }
            }
            Ok(None) => break,
            Err(e) => {
                tracing::warn!(conn, pid, error = %e, "closing");
                break;
            }
        }
    }
    let _ = events.send(Event::Gone { conn });
}

/// Reads one message and its descriptors; `None` when the peer has closed.
///
/// # Errors
/// The read failed, the packet is not one message, or it carries another number of descriptors than the
/// message says.
fn read_msg(
    stream: &SeqStream,
    buf: &mut [u8],
) -> anyhow::Result<Option<(ToKeeper, Vec<OwnedFd>)>> {
    let (n, fds) = recv_with_fds(stream, buf, MAX_FDS).context("receive")?;
    if n == 0 && fds.is_empty() {
        return Ok(None);
    }
    let msg: ToKeeper = decode(&buf[..n])?;
    if fds.len() != msg.fd_count() {
        bail!(
            "{msg:?} carried {} descriptors, not {}",
            fds.len(),
            msg.fd_count()
        );
    }
    Ok(Some((msg, fds)))
}
