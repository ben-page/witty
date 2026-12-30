//! One connection to the control socket: reads its requests, hands them to the [`ControlSink`] and writes the
//! replies.
//!
//! Two threads for each. The connection's own thread reads, so that it sees at once when the peer leaves, even while
//! a call is worked on or a question is open; a second one waits for replies and writes them. Both block without a
//! timeout, so an idle waiter costs two parked threads and no wake-ups. One thread for both would have to look at the
//! socket and the reply channel in turn, many times a second for every waiter and for days, or need its replies to
//! come through a descriptor instead of a channel.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, select};
use witty_core::messaging::AgentProcess;
use witty_platform::{Stream, peer_pid, shutdown_stream};

use super::wire::{
    ControlReply, ControlRequest, LineReader, REPLY_LINE_MAX, REQUEST_LINE_MAX, to_line, write_line,
};

/// Connections served at once for calls, an open question included.
pub(super) const CALL_SLOTS: usize = 64;
/// Waiters served at once, counted apart from the calls.
pub(super) const WAITER_SLOTS: usize = 256;
/// Most replies a peer may leave unread before its next request closes the connection.
pub(super) const MAX_UNREAD_REPLIES: usize = 64;
/// Process names that are shells: they only carry a call from the agent that ran them.
const SHELLS: [&str; 5] = ["sh", "bash", "dash", "zsh", "fish"];

/// A process above another one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ancestor {
    /// The process.
    pub process: AgentProcess,
    /// Its name, as the kernel has it.
    pub name: String,
}

/// The ancestors of a process, nearest first, without the process itself; empty when it is gone. It must leave out
/// what it cannot read together with everything above it. Called on the connection's thread, so it may read `/proc`.
pub type Ancestors = Arc<dyn Fn(u32) -> Vec<Ancestor> + Send + Sync>;

/// One connection to the control socket. Never used again while the process runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConnectionId(u64);

impl From<u64> for ConnectionId {
    fn from(raw: u64) -> Self {
        Self(raw)
    }
}

/// A request that reached the control socket.
#[derive(Debug)]
pub struct ControlCall {
    /// The connection it came on, the same for all of its requests: an [`Answer`](ControlRequest::Answer) belongs to
    /// the question asked on that connection.
    pub connection: ConnectionId,
    /// What is asked.
    pub request: ControlRequest,
    /// The agent that the calling process belongs to: its nearest ancestor that is not a shell, read when it
    /// connected. `None` when there is none or it cannot be told.
    pub agent_process: Option<AgentProcess>,
    /// Takes the replies, in order: one channel for all requests of the connection. It is unbounded, so `send` never
    /// blocks; it fails once the connection is closed. The peer waits for a reply without a limit, so each request
    /// needs one. An answer and the question's own request share theirs.
    pub reply: Sender<ControlReply>,
    /// Never holds a message. It disconnects as soon as the connection closes, whichever side closed it.
    pub gone: Receiver<()>,
}

/// Takes the requests of the control socket.
///
/// # Contract
/// `call` runs on the connection's thread, for many connections at once, and in order for the requests of one. It
/// must not block: hand the call over and return. It is not called again once
/// [`ControlListener::release`](crate::ControlListener::release) has returned.
pub trait ControlSink: Send + Sync {
    /// Takes one request.
    fn call(&self, c: ControlCall);
}

/// The times a test shortens or lengthens.
#[derive(Clone, Copy)]
pub(super) struct Limits {
    /// How long a peer has for its whole first line.
    pub(super) first_line: Duration,
    /// How long a peer has to take one reply.
    pub(super) write: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            first_line: Duration::from_secs(2),
            write: Duration::from_secs(5),
        }
    }
}

/// What the accept thread and every connection use.
pub(super) struct Shared {
    pub(super) ancestors: Ancestors,
    pub(super) sink: Arc<dyn ControlSink>,
    pub(super) limits: Limits,
    pub(super) stop: Arc<AtomicBool>,
    /// Disconnects when the listener stops, after `stop` is set.
    pub(super) stopping: Receiver<()>,
    pub(super) calls: Slots,
    pub(super) waiters: Slots,
}

/// A bounded number of places.
pub(super) struct Slots {
    used: Arc<AtomicUsize>,
    most: usize,
}

/// A place taken; free again when dropped, however its thread ends.
pub(super) struct Slot(Arc<AtomicUsize>);

impl Slots {
    pub(super) fn new(most: usize) -> Self {
        Self {
            used: Arc::new(AtomicUsize::new(0)),
            most,
        }
    }

    pub(super) fn take(&self) -> Option<Slot> {
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < self.most).then_some(n + 1)
            })
            .ok()
            .map(|_| Slot(Arc::clone(&self.used)))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What a connection counts as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Call,
    Waiter,
}

impl Kind {
    fn of(request: &ControlRequest) -> Self {
        match request {
            ControlRequest::Wait { .. } => Self::Waiter,
            ControlRequest::List { .. }
            | ControlRequest::Send { .. }
            | ControlRequest::Reply { .. }
            | ControlRequest::Read { .. }
            | ControlRequest::Answer { .. } => Self::Call,
        }
    }
}

pub(super) fn busy() -> ControlReply {
    ControlReply::error(
        "busy",
        "Witty is serving too many agents at once. Try again later.",
    )
}

/// Serves one connection until it ends.
pub(super) fn serve(stream: &Stream, opening: Slot, shared: &Shared) {
    // At once: the longer ago the peer connected, the likelier its pid is another process's.
    let agent_process = peer_pid(stream).and_then(|pid| agent_among(&(shared.ancestors)(pid)));
    let (reply, replies) = crossbeam_channel::unbounded();
    let (open, gone) = crossbeam_channel::bounded(0);
    let connection = Connection {
        id: next_connection(),
        agent_process,
        reply,
        gone: gone.clone(),
    };
    let last = thread::scope(|threads| {
        let writer = thread::Builder::new()
            .name("witty-control-write".to_owned())
            .spawn_scoped(threads, || write_replies(stream, &replies, &gone, shared));
        if let Err(e) = writer {
            tracing::warn!(error = %e, "no thread for a control connection's replies; dropped");
            return None;
        }
        read_requests(stream, &connection, open, opening, shared)
    });
    // The writer has ended, so this comes after every other reply.
    if let Some(last) = last {
        write_reply(stream, &last, shared.limits.write);
    }
}

/// A connection id no other connection of this process has, also not one of an earlier listener.
fn next_connection() -> ConnectionId {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    ConnectionId(NEXT.fetch_add(1, Ordering::Relaxed))
}

/// What the calls of one connection share.
struct Connection {
    id: ConnectionId,
    agent_process: Option<AgentProcess>,
    reply: Sender<ControlReply>,
    gone: Receiver<()>,
}

/// Hands each request to the sink until the peer leaves, the listener stops or a request is refused; then returns
/// the refusal to write, if any. `open` is dropped on return, which disconnects the calls' `gone`.
fn read_requests(
    stream: &Stream,
    connection: &Connection,
    open: Sender<()>,
    opening: Slot,
    shared: &Shared,
) -> Option<ControlReply> {
    let _open = open;
    let mut lines = LineReader::new(REQUEST_LINE_MAX);
    let mut timeout = Some(shared.limits.first_line);
    let mut held = (None, opening);
    loop {
        let line = match lines.next(stream, timeout.take()) {
            Ok(Some(line)) => line,
            Ok(None) => return None,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                return Some(ControlReply::error("too_long", "The request is too long."));
            }
            Err(e) => {
                tracing::debug!(error = %e, "control connection dropped");
                return None;
            }
        };
        if shared.stop.load(Ordering::Acquire) {
            return None;
        }
        let request = match ControlRequest::parse(&line) {
            Ok(request) => request,
            Err(refusal) => return Some(refusal),
        };
        let kind = Kind::of(&request);
        if held.0 != Some(kind) {
            let slots = match kind {
                Kind::Call => &shared.calls,
                Kind::Waiter => &shared.waiters,
            };
            let Some(slot) = slots.take() else {
                return Some(busy());
            };
            held = (Some(kind), slot);
        }
        if connection.reply.len() >= MAX_UNREAD_REPLIES {
            tracing::debug!("a control peer does not read its replies; closed");
            let _ = shutdown_stream(stream);
            return None;
        }
        shared.sink.call(ControlCall {
            connection: connection.id,
            request,
            agent_process: connection.agent_process,
            reply: connection.reply.clone(),
            gone: connection.gone.clone(),
        });
    }
}

/// Writes the replies until the reader ends, the listener stops or the peer takes no more. In the last two cases it
/// closes the connection, which ends the reader. Replies given before the end are still written.
fn write_replies(
    stream: &Stream,
    replies: &Receiver<ControlReply>,
    gone: &Receiver<()>,
    shared: &Shared,
) {
    let timeout = shared.limits.write;
    let close = loop {
        let reply = select! {
            recv(replies) -> reply => reply,
            recv(gone) -> _ => break false,
            recv(shared.stopping) -> _ => break true,
        };
        // The reader holds a sender for as long as `gone` is connected.
        let Ok(reply) = reply else { break false };
        if !write_reply(stream, &reply, timeout) {
            let _ = shutdown_stream(stream);
            return;
        }
    };
    let written = replies
        .try_iter()
        .all(|reply| write_reply(stream, &reply, timeout));
    if close || !written {
        let _ = shutdown_stream(stream);
    }
}

/// Writes `reply`; false when the peer did not take it.
pub(super) fn write_reply(stream: &Stream, reply: &ControlReply, timeout: Duration) -> bool {
    let written = to_line(reply, REPLY_LINE_MAX).and_then(|l| write_line(stream, &l, timeout));
    if let Err(e) = &written {
        tracing::debug!(error = %e, "control reply not written");
    }
    written.is_ok()
}

/// The agent process among `ancestors`: the nearest that is not a shell. An agent that another one runs, also
/// through shells, is itself the answer, and not the outer one.
pub(super) fn agent_among(ancestors: &[Ancestor]) -> Option<AgentProcess> {
    ancestors
        .iter()
        .find(|a| !SHELLS.contains(&a.name.as_str()))
        .map(|a| a.process)
}
