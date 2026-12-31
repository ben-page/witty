//! One connection to the control socket: hands its request to the [`ControlSink`] and writes the replies.
//!
//! A connection carries one request. While that is open, only the answer to a question asked about it is taken. The
//! first reply that is no question ends the connection, so it holds its slot no longer than its request needs.
//!
//! Two threads for each. The connection's own thread reads, so that it sees at once when the peer leaves, even while
//! a call is worked on or a question is open; a second one waits for replies and writes them. Both block without a
//! timeout, so an idle waiter costs two parked threads and no wake-ups. One thread for both would have to look at the
//! socket and the reply channel in turn, many times a second for every waiter and for days, or need its replies to
//! come through a descriptor instead of a channel.

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, TryRecvError, select};
use witty_core::messaging::AgentProcess;
use witty_platform::{Stream, peer_pid, shutdown_stream_read};

use super::wire::{
    ControlReply, ControlRequest, LineReader, REPLY_LINE_MAX, REQUEST_LINE_MAX, UNANSWERED,
    to_line, write_line,
};

/// Connections served at once for calls, an open question included.
pub(super) const CALL_SLOTS: usize = 64;
/// Waiters served at once, counted apart from the calls.
pub(super) const WAITER_SLOTS: usize = 256;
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
    /// The connection it came on. An [`Answer`](ControlRequest::Answer) comes as a call of its own with the same id as
    /// the request it is about; no other call shares one.
    pub connection: ConnectionId,
    /// What is asked.
    pub request: ControlRequest,
    /// The agent that the calling process belongs to: its nearest ancestor that is not a shell, read when it
    /// connected. `None` when there is none or it cannot be told.
    pub agent_process: Option<AgentProcess>,
    /// For an answer, how long after its question was given to the peer it came. The connection's own threads time it,
    /// so it does not grow while the call waits for the sink. `None` for every other request.
    pub answered_after: Option<Duration>,
    /// Takes the replies.
    pub reply: ReplySender,
    /// Never holds a message. It disconnects as soon as the connection closes, whichever side closed it.
    pub gone: Receiver<()>,
}

/// Gives the replies to one request. Any number of [`Ask`](ControlReply::Ask)s come first; the first other reply is the
/// last, and closes the connection. An answer's sender and the one of the request it is about are the same.
///
/// When every copy is dropped before that last reply, the peer gets an `unanswered` error: keep one for as long as the
/// request is worked on or a question about it is open.
#[derive(Clone, Debug)]
pub struct ReplySender(Arc<Outbox>);

#[derive(Debug)]
struct Outbox {
    queue: Sender<Queued>,
    end: Arc<End>,
}

/// How a connection's end and the replies taken for it meet: a reply is queued before the end, which then finds it, or
/// is refused. The channel alone does not give that. A reply sent just as the receiver goes, by a sender that is then
/// dropped, can be freed later and on the sender's thread.
#[derive(Debug, Default)]
struct End {
    /// Held to queue a reply and to set the end, for no longer than that.
    closed: Mutex<bool>,
    /// Whether a taken reply was dropped unwritten.
    lost: AtomicBool,
}

impl End {
    /// A thread that panicked with the lock left a plain flag, which is still right.
    fn closed(&self) -> MutexGuard<'_, bool> {
        self.closed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The connection had ended, so the reply was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the control connection is closed")]
pub struct ConnectionClosed;

impl ReplySender {
    /// Queues `reply`. A reply taken here is written, or else the connection is reported to
    /// [`ControlSink::undelivered`].
    ///
    /// Never waits for the peer or its socket: it takes a lock that is only ever held to look at a flag and queue one
    /// reply, or to set the flag.
    ///
    /// # Errors
    /// [`ConnectionClosed`]; there is no report then.
    pub fn send(&self, reply: ControlReply) -> Result<(), ConnectionClosed> {
        let closed = self.0.end.closed();
        if *closed {
            return Err(ConnectionClosed);
        }
        let queued = Queued {
            reply,
            settled: false,
            end: Arc::clone(&self.0.end),
        };
        self.0.queue.send(queued).map_err(|_| ConnectionClosed)
    }
}

/// A reply on its way. One dropped before it is settled marks its connection.
struct Queued {
    reply: ControlReply,
    settled: bool,
    end: Arc<End>,
}

impl Drop for Queued {
    fn drop(&mut self) {
        if !self.settled {
            self.end.lost.store(true, Ordering::Release);
        }
    }
}

/// Takes the requests of the control socket.
///
/// # Contract
/// Both methods run on a connection's thread, for many connections at once, and must not block: hand over and return.
/// A panic in `call` ends that connection. `undelivered` is not called for it, even if a reply was taken and not written.
/// Neither is called again once [`ControlListener::release`](crate::ControlListener::release) has returned.
pub trait ControlSink: Send + Sync {
    /// Takes one request.
    fn call(&self, c: ControlCall);

    /// A reply for `connection` was taken but not written: the peer had left, did not read in time, or the connection
    /// closed first. Called at most once for a connection, after its calls' `gone` has disconnected.
    ///
    /// It cannot tell a reply that the kernel took and the peer never read, because it died or closed just then.
    fn undelivered(&self, connection: ConnectionId);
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

impl Shared {
    /// The slots `request` counts for as a connection's first; `None` for one that cannot be the first.
    fn slots(&self, request: &ControlRequest) -> Option<&Slots> {
        match request {
            ControlRequest::Wait { .. } => Some(&self.waiters),
            ControlRequest::List { .. }
            | ControlRequest::Send { .. }
            | ControlRequest::Reply { .. }
            | ControlRequest::Read { .. } => Some(&self.calls),
            ControlRequest::Answer { .. } => None,
        }
    }
}

pub(super) fn busy() -> ControlReply {
    ControlReply::error(
        "busy",
        "Witty is serving too many agents at once. Try again later.",
    )
}

pub(super) fn restarting() -> ControlReply {
    ControlReply::error(
        "restarting",
        "Witty is restarting and did not take this request. Send it again.",
    )
}

/// Serves one connection until it ends.
pub(super) fn serve(stream: &Stream, opening: Slot, shared: &Shared) {
    // The pid is the one the kernel recorded at the connect. A peer that has exited since can have left it to another
    // process, whose agent is then named here. That is accepted: it needs the pid to come round again within this
    // moment, and nobody is left to read the replies.
    let agent_process = peer_pid(stream).and_then(|pid| agent_among(&(shared.ancestors)(pid)));
    let (queue, replies) = crossbeam_channel::unbounded();
    let end = Arc::new(End::default());
    let reply = ReplySender(Arc::new(Outbox {
        queue,
        end: Arc::clone(&end),
    }));
    let (open, gone) = crossbeam_channel::bounded(0);
    let connection = Connection {
        id: next_connection(),
        agent_process,
        gone: gone.clone(),
        asked: Mutex::default(),
    };
    let refusal = thread::scope(|threads| {
        let writer = thread::Builder::new()
            .name("witty-control-write".to_owned())
            .spawn_scoped(threads, || {
                write_replies(stream, &replies, &connection, shared)
            });
        let writer = match writer {
            Ok(writer) => writer,
            Err(e) => {
                tracing::warn!(error = %e, "no thread for a control connection's replies");
                return Some(busy());
            }
        };
        let mut first = Some(reply);
        let refusal = read_requests(stream, &connection, &mut first, opening, shared);
        // In this order: the writer takes the end of the senders alone for a request nobody can answer any more.
        drop(open);
        drop(first);
        let unfinished = writer.join().unwrap_or(false);
        refusal.filter(|_| unfinished)
    });
    if let Some(refusal) = refusal {
        write_reply(stream, &refusal, shared.limits.write);
    }
    if close(&replies, &end) {
        shared.sink.undelivered(connection.id);
    }
}

/// Ends the taking of replies: `send` fails from here on, and what is still queued is dropped. True when a reply was
/// lost.
fn close(replies: &Receiver<Queued>, end: &End) -> bool {
    *end.closed() = true;
    // Nothing is added any more, so this finds every reply that was taken.
    replies.try_iter().for_each(drop);
    end.lost.load(Ordering::Acquire)
}

/// A connection id no other connection of this process has, also not one of an earlier listener.
fn next_connection() -> ConnectionId {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    ConnectionId(NEXT.fetch_add(1, Ordering::Relaxed))
}

/// What a connection's two threads share.
struct Connection {
    id: ConnectionId,
    agent_process: Option<AgentProcess>,
    gone: Receiver<()>,
    /// When the question that is not answered yet was given to the peer.
    asked: Mutex<Option<Instant>>,
}

impl Connection {
    /// The call for `request`; for an answer, `answered_after` is how long its question was out.
    fn call(
        &self,
        request: ControlRequest,
        reply: ReplySender,
        answered_after: Option<Duration>,
    ) -> ControlCall {
        ControlCall {
            connection: self.id,
            request,
            agent_process: self.agent_process,
            answered_after,
            reply,
            gone: self.gone.clone(),
        }
    }

    /// A thread that panicked with the lock left a plain time, which is still right.
    fn asked(&self) -> MutexGuard<'_, Option<Instant>> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Hands the connection's request to the sink with the sender `first`, then the answers to its questions, until the
/// peer leaves, the writer or the listener ends the connection, or a request is refused; returns the refusal, if any.
fn read_requests(
    stream: &Stream,
    connection: &Connection,
    first: &mut Option<ReplySender>,
    opening: Slot,
    shared: &Shared,
) -> Option<ControlReply> {
    let mut lines = LineReader::new(REQUEST_LINE_MAX);
    let request = next_request(&mut lines, stream, Some(shared.limits.first_line));
    if shared.stop.load(Ordering::Acquire) {
        // Whether or not a request came: none was taken.
        return Some(restarting());
    }
    let request = match request {
        Ok(request) => request,
        Err(end) => return end,
    };
    let Some(slots) = shared.slots(&request) else {
        return Some(ControlReply::error(
            "bad_request",
            "There is no question to answer.",
        ));
    };
    // Free again when this returns, before `gone` disconnects.
    let Some(_slot) = slots.take() else {
        return Some(busy());
    };
    drop(opening);
    let reply = first.take()?;
    // Never a sender of its own while the request is open, which would hide that all others are gone.
    let again: Weak<Outbox> = Arc::downgrade(&reply.0);
    shared.sink.call(connection.call(request, reply, None));
    loop {
        let request = match next_request(&mut lines, stream, None) {
            Ok(request) => request,
            Err(end) => return end,
        };
        let asked = match request {
            ControlRequest::Answer { .. } => connection.asked().take(),
            ControlRequest::List { .. }
            | ControlRequest::Send { .. }
            | ControlRequest::Reply { .. }
            | ControlRequest::Read { .. }
            | ControlRequest::Wait { .. } => None,
        };
        let Some(asked) = asked else {
            return Some(ControlReply::error(
                "bad_request",
                "This connection has an open request and takes no other.",
            ));
        };
        let answered_after = Some(asked.elapsed());
        if shared.stop.load(Ordering::Acquire) {
            return None;
        }
        // Without a sender left, the writer ends the connection.
        let reply = ReplySender(again.upgrade()?);
        shared
            .sink
            .call(connection.call(request, reply, answered_after));
    }
}

/// The next request, waiting for `timeout` in all.
///
/// # Errors
/// The connection's end, with the refusal to write, if any.
fn next_request(
    lines: &mut LineReader,
    stream: &Stream,
    timeout: Option<Duration>,
) -> Result<ControlRequest, Option<ControlReply>> {
    match lines.next(stream, timeout) {
        Ok(Some(line)) => ControlRequest::parse(&line).map_err(Some),
        Ok(None) => Err(None),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Err(Some(ControlReply::error(
            "too_long",
            "The request is too long.",
        ))),
        Err(e) => {
            tracing::debug!(error = %e, "control connection dropped");
            Err(None)
        }
    }
}

/// Writes the replies until the last one, or until the reader or the listener ends the connection, in which case the
/// replies already given are still written. Then it ends the reader. True when the peer can still be told that its
/// request is refused: it got no last reply, and took what it got.
fn write_replies(
    stream: &Stream,
    replies: &Receiver<Queued>,
    connection: &Connection,
    shared: &Shared,
) -> bool {
    let write = |queued| write_queued(stream, queued, connection, shared.limits.write);
    let unfinished = loop {
        select! {
            recv(replies) -> queued => match queued {
                Ok(queued) => if !write(queued) { break false },
                // The reader drops its sender only after `gone` has disconnected.
                Err(_) if connection.gone.try_recv() == Err(TryRecvError::Disconnected) => break true,
                Err(_) => {
                    let unanswered = ControlReply::error(
                        UNANSWERED,
                        "Witty gave no answer. It may have carried the request out all the same.",
                    );
                    write_reply(stream, &unanswered, shared.limits.write);
                    break false;
                }
            },
            recv(connection.gone) -> _ => break replies.try_iter().all(write),
            recv(shared.stopping) -> _ => break replies.try_iter().all(write),
        }
    };
    let _ = shutdown_stream_read(stream);
    unfinished
}

/// Writes one reply of the sink's. True when more can follow: it was a question, and the peer took it.
fn write_queued(
    stream: &Stream,
    mut queued: Queued,
    connection: &Connection,
    timeout: Duration,
) -> bool {
    let asks = matches!(queued.reply, ControlReply::Ask { .. });
    if asks {
        // Before the write: the answer can come at once.
        *connection.asked() = Some(Instant::now());
    }
    match write_reply(stream, &queued.reply, timeout) {
        Written::Yes => {
            queued.settled = true;
            asks
        }
        Written::Refused => {
            queued.settled = true;
            false
        }
        Written::No => false,
    }
}

/// What became of a reply.
#[derive(PartialEq, Eq)]
pub(super) enum Written {
    Yes,
    /// It was over the limit, and the peer was told so instead.
    Refused,
    No,
}

pub(super) fn write_reply(stream: &Stream, reply: &ControlReply, timeout: Duration) -> Written {
    let (line, written) = match to_line(reply, REPLY_LINE_MAX) {
        Ok(line) => (Ok(line), Written::Yes),
        Err(e) => {
            tracing::warn!(error = %e, "a control reply cannot be sent");
            let instead = ControlReply::error("reply_too_long", "Witty's answer is too long.");
            (to_line(&instead, REPLY_LINE_MAX), Written::Refused)
        }
    };
    match line.and_then(|line| write_line(stream, &line, timeout)) {
        Ok(()) => written,
        Err(e) => {
            tracing::debug!(error = %e, "control reply not written");
            Written::No
        }
    }
}

/// The agent process among `ancestors`, which are nearest first: the nearest that is not a shell. An agent that another
/// one runs, also through shells, is itself the answer, and not the outer one.
#[must_use]
pub fn agent_among(ancestors: &[Ancestor]) -> Option<AgentProcess> {
    ancestors
        .iter()
        .find(|a| !SHELLS.contains(&a.name.as_str()))
        .map(|a| a.process)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read as _;
    use witty_platform::{accept, connect_at, listen_at};

    fn queue() -> (ReplySender, Receiver<Queued>, Arc<End>) {
        let (queue, replies) = crossbeam_channel::unbounded();
        let end = Arc::new(End::default());
        let outbox = Outbox {
            queue,
            end: Arc::clone(&end),
        };
        (ReplySender(Arc::new(outbox)), replies, end)
    }

    #[test]
    fn a_reply_is_either_refused_or_marked_as_lost() {
        let (reply, replies, end) = queue();
        reply.send(ControlReply::Replaced).unwrap();
        assert!(close(&replies, &end), "it was taken");
        let (reply, replies, end) = queue();
        assert!(!close(&replies, &end));
        assert_eq!(reply.send(ControlReply::Replaced), Err(ConnectionClosed));
        assert!(!close(&replies, &end), "the sender knows");
    }

    /// The router sends its last reply and lets go of the request while the connection ends. Each round races the two;
    /// nobody writes, so a taken reply is a lost one.
    #[test]
    fn a_last_reply_that_races_with_the_end_is_refused_or_marked_as_lost() {
        const ROUNDS: u32 = 100_000;
        let (hand, handed) = crossbeam_channel::bounded::<(ReplySender, u32)>(0);
        let (told, taken) = crossbeam_channel::bounded(0);
        let router = thread::spawn(move || {
            for (reply, spins) in handed {
                for _ in 0..spins {
                    std::hint::spin_loop();
                }
                let ok = reply.send(ControlReply::Replaced).is_ok();
                drop(reply);
                told.send(ok).unwrap();
            }
        });
        let (mut lost_rounds, mut unnoticed) = (0, 0);
        for round in 0..ROUNDS {
            let (reply, replies, end) = queue();
            hand.send((reply, round % 61)).unwrap();
            for _ in 0..round % 67 * 4 {
                std::hint::spin_loop();
            }
            let noticed = close(&replies, &end);
            let taken = taken.recv().unwrap();
            assert!(taken || !noticed, "a refused reply is marked too");
            lost_rounds += u32::from(taken);
            unnoticed += u32::from(taken && !noticed);
        }
        drop(hand);
        router.join().unwrap();
        assert_eq!(
            unnoticed, 0,
            "of {lost_rounds} taken replies in {ROUNDS} rounds"
        );
    }

    /// The reader refused the first request: no sender is left, but the refusal is still to be written.
    #[test]
    fn a_reader_that_ended_is_not_taken_for_an_unanswered_request() {
        struct Nobody;
        impl ControlSink for Nobody {
            fn call(&self, _: ControlCall) {}
            fn undelivered(&self, _: ConnectionId) {}
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("control.sock");
        let listener = listen_at(&path).unwrap();
        let (_running, stopping) = crossbeam_channel::bounded(0);
        let shared = Shared {
            ancestors: Arc::new(|_| Vec::new()),
            sink: Arc::new(Nobody),
            limits: Limits::default(),
            stop: Arc::default(),
            stopping,
            calls: Slots::new(1),
            waiters: Slots::new(1),
        };
        // Both ends are ready at once, and either can be seen first.
        for _ in 0..50 {
            let peer = connect_at(&path).unwrap();
            let stream = accept(&listener).unwrap();
            let (reply, replies, _) = queue();
            let (open, gone) = crossbeam_channel::bounded(0);
            drop((open, reply));
            let connection = Connection {
                id: next_connection(),
                agent_process: None,
                gone,
                asked: Mutex::default(),
            };
            assert!(write_replies(&stream, &replies, &connection, &shared));
            drop(stream);
            let mut got = Vec::new();
            (&peer).read_to_end(&mut got).unwrap();
            assert_eq!(got, b"");
        }
    }
}
