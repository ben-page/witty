//! The server's half of the keeper (ADR-0037, #372), Linux only. A server the keeper started (`--keeper`) connects
//! to it as a server ([`connect`]) and is the [`TerminalKeeper`] the router registers and closes terminals with
//! ([`KeeperLink`]). The starter's half, which asks the keeper to start a server, is `daemon::keeper`.
//!
//! Nothing here blocks the router: [`KeeperLink::register`] and [`KeeperLink::close`] never wait. With nothing waiting
//! to be sent, a message is sent on the caller's thread, so it is in the keeper's socket when the call returns, and the
//! kernel delivers it, descriptors included, even if this process is killed next (#428). Otherwise, or when the socket
//! is full, it joins a backlog behind everything sent before, so a `SIGKILL` while a backlog exists still loses what it
//! holds (the newest terminal's `Register`, say). The backlog holds at most an eighth of the descriptor limit in
//! messages, up to [`QUEUE_CAP`] (`cap`); past it the link ends, as after a failed send (#431). Two threads own the
//! socket (ADR-0060): `jetty-keeper-link-write` sends the backlog, and `jetty-keeper-link-read` takes what the keeper
//! says: orphans, the terminals that ended while no server owned them (`Ended`) and the end of their list for
//! [`KeeperLink::take_orphans`], an orphan's exit code for that orphan's `exit` receiver, the answers to `List` (any
//! `HeldMore` parts, then the final `Held` that counts it answered, the one [`KeeperLink::finish`] waits for), and the
//! end of the connection. An orphan that comes once `take_orphans` has returned (the keeper's list was not whole) is
//! handed to the router, which takes it over into the "Recovered" workspace (`KeeperEvents::late_orphan`); its exit
//! code still reaches it.
//!
//! The link speaks the lower of the keeper's version and its own (`Welcome`), and sends only messages that version
//! has. A packet it cannot read (a newer keeper's message, say) is skipped with a `warn`. When the router knows
//! whether the server can hand itself over ([`TerminalKeeper::can_hand_over`]), the link says which takeover protocol
//! and build it is (`ServerInfo`; protocol 0 when it cannot), so a newer build offers an upgrade only for a server
//! that can; the keeper's `HandoffRequested` (an upgrade's channel to the new server) goes to the router.
//!
//! When the keeper goes while the server runs, a send to it fails or the backlog is full, the link logs it at `warn`,
//! reports it once (the router tells every window open then, or the next to attach when none is, and the Overview says
//! it from then on) and shuts the connection down; from then on every call does nothing. The server runs on, its
//! terminals no longer protected from a crash; a later keeper is not used, since it would not be the server's parent.
//!
//! The file stays whole: its reader (`read`), its takes (`take`) and its backlog's cap (`cap`) are their own modules,
//! and what is left is the link itself (its connect, its queue, its loss and its writer) and the [`TerminalKeeper`] it
//! is.

use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use jetty_core::TerminalId;
use jetty_platform::{
    SeqStream, keeper_socket_in, open_file_limit, own_euid, send_with_fds, seq_connect_at,
    try_send_with_fds, wait_readable,
};
use jetty_protocol::handoff::TAKEOVER_PROTO;
use jetty_protocol::keeper::{FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, encode};
use jetty_server::{BUILD, KeeperEvents, Orphan, TakeIncomplete, TakenOrphans, TerminalKeeper};

/// How long the server waits for the keeper's `Welcome`.
pub(crate) const HELLO_WAIT: Duration = Duration::from_secs(2);
/// How long [`TerminalKeeper::take_orphans`] waits for the keeper's `OrphansDone`: the link's one bounded wait, called
/// once, as the server starts, before the router runs.
pub(crate) const ORPHANS_WAIT: Duration = Duration::from_secs(2);
/// How long a stopping server waits for the keeper to have handled its last closes ([`KeeperLink::finish`]).
pub(crate) const FINISH_WAIT: Duration = Duration::from_secs(1);
/// How long a server leaving its terminals to the keeper waits for the link's backlog to be written
/// ([`KeeperLink::flush`]).
pub(crate) const FLUSH_WAIT: Duration = Duration::from_secs(1);
/// How long an upgrade's new server waits for the keeper's answer to `TakeOver`: the keeper answers at once.
pub(crate) const TAKE_OVER_WAIT: Duration = Duration::from_secs(2);
/// The most messages the link's backlog ever holds (queued plus the one being sent; a `Register` holds 2
/// descriptors), with no descriptor limit or a high one; a lower limit lowers it (`cap::queue_cap`). A message past
/// the cap ends the link, as a failed send does: a keeper that far behind has stopped reading, and dropping
/// one message instead (a `Close`, say) would leave a program that never gets its hangup.
pub(crate) const QUEUE_CAP: usize = 1024;

/// How the keeper answered an upgrade's new server's `TakeOver` ([`KeeperLink::take_over`]).
#[derive(Debug)]
pub(crate) enum TakeOverAnswer {
    /// Paired with the running server `old`: this server's end of the handoff channel.
    Channel {
        /// The old server's pid.
        old: u32,
        /// This server's end of the channel.
        channel: OwnedFd,
    },
    /// Another upgrade is in progress (the starter was told so too).
    Busy,
    /// No upgrade: nothing to take over from (the keeper's line says why), or no answer.
    Refused(String),
}

/// Connects to the keeper listening at `socket`, says `Hello` as a server and waits up to [`HELLO_WAIT`] for its
/// `Welcome`, then starts the link's threads. `lost` is called, once, if the keeper goes (or a send to it fails, or the
/// backlog is full) while the server runs; `handoff` with each `HandoffRequested`: the newer client's path and this
/// server's end of the channel to the new server (ADR-0037); `late` with each orphan that comes once the take of the
/// orphans has returned, for the router to take over. `handoff` and `late` are called on the link's reader thread,
/// `lost` on whichever thread saw the end: the reader, the writer, or a caller of the link (then under the backlog's
/// lock). None may block or call the link.
///
/// # Errors
/// Nothing listens there, the listener runs as another user, the keeper refused (another protocol), closed the
/// connection (this process is not a server it started) or did not answer in time, or the link's threads could
/// not start.
pub(crate) fn connect(
    socket: &Path,
    lost: impl Fn() + Send + Sync + 'static,
    handoff: impl Fn(Vec<u8>, OwnedFd) + Send + Sync + 'static,
    late: impl Fn(Orphan) + Send + Sync + 'static,
) -> anyhow::Result<KeeperLink> {
    connect_capped(socket, queue_cap(open_file_limit()), lost, handoff, late)
}

/// [`connect`], the link's backlog holding at most `cap` messages.
fn connect_capped(
    socket: &Path,
    cap: usize,
    lost: impl Fn() + Send + Sync + 'static,
    handoff: impl Fn(Vec<u8>, OwnedFd) + Send + Sync + 'static,
    late: impl Fn(Orphan) + Send + Sync + 'static,
) -> anyhow::Result<KeeperLink> {
    let stream = seq_connect_at(socket)?;
    let uid = stream.peer_uid().context("the keeper's user")?;
    if uid != own_euid() {
        bail!("{} belongs to user {uid}, not this one", socket.display());
    }
    send(
        &stream,
        &ToKeeper::Hello {
            proto: KEEPER_PROTO,
            role: Role::Server,
        },
        &[],
    )?;
    if !wait_readable(&stream, Some(HELLO_WAIT)).context("wait for the keeper")? {
        bail!("the keeper did not answer within {HELLO_WAIT:?}");
    }
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let proto = match recv(&stream, &mut buf)? {
        Received::Msg(FromKeeper::Welcome { proto }, _) if proto >= 1 => proto.min(KEEPER_PROTO),
        Received::Msg(FromKeeper::Refused { keeper_proto }, _) => {
            bail!("the keeper speaks keeper protocol {keeper_proto}, this server {KEEPER_PROTO}")
        }
        Received::Msg(other, _) => {
            bail!("the keeper answered a hello with {}", other.name())
        }
        Received::Skipped(why) => bail!("the keeper's answer to a hello cannot be read: {why}"),
        Received::Closed => {
            bail!("the keeper closed the connection: it did not start this server")
        }
    };
    KeeperLink::start(stream, proto, cap, lost, handoff, late)
        .context("start the keeper link's threads")
}

/// The keeper link of a server the keeper started (`wanted`, from `--keeper`): connected to the keeper's socket in
/// `runtime`, reporting its loss through `events`. `None` without `--keeper`, and when the connection fails, which
/// is logged at `warn`: the server then runs without a keeper, its terminals unprotected from a crash.
pub(crate) fn link(wanted: bool, runtime: &Path, events: KeeperEvents) -> Option<Arc<KeeperLink>> {
    if !wanted {
        return None;
    }
    let requests = events.clone();
    let handoff =
        move |client: Vec<u8>, channel: OwnedFd| requests.handoff_requested(client, channel);
    let orphans = events.clone();
    let late = move |orphan: Orphan| orphans.late_orphan(orphan);
    match connect(
        &keeper_socket_in(runtime),
        move || events.lost(),
        handoff,
        late,
    ) {
        Ok(link) => {
            tracing::info!("connected to the keeper");
            Some(Arc::new(link))
        }
        Err(e) => {
            tracing::warn!(
                error = %format!("{e:#}"),
                "running without the keeper: terminals will not outlive a crash of this server"
            );
            None
        }
    }
}

/// Sends `msg` with `fds` as one packet.
///
/// # Errors
/// The message cannot be encoded, or the send failed.
fn send(stream: &SeqStream, msg: &ToKeeper, fds: &[BorrowedFd<'_>]) -> anyhow::Result<()> {
    let bytes = encode(msg)?;
    send_with_fds(stream, &bytes, fds).context("send to the keeper")
}

/// One message to the keeper with the descriptors that travel beside it (closed once sent).
struct Out {
    msg: ToKeeper,
    fds: Vec<OwnedFd>,
}

/// The end of the link, shared by its two threads: reported once, by whichever sees it first.
struct Loss {
    /// The link has ended: every call does nothing.
    lost: AtomicBool,
    /// The server is stopping: the keeper going is no news.
    ending: AtomicBool,
    /// Tells the router the keeper is gone, so it tells the windows open now, or the next to attach, and the Overview
    /// says it from then on.
    notify: Box<dyn Fn() + Send + Sync>,
}

/// Hands the router a `HandoffRequested`: the newer client's path and this server's end of the channel.
pub(crate) type Handoff = Box<dyn Fn(Vec<u8>, OwnedFd) + Send + Sync>;

/// The answers to `List`, counted in order on both sides: the keeper answers each `List` with one final `Held`, after
/// any `HeldMore` parts, in the order asked, so the `n`th `Held` read means the keeper has handled everything sent
/// before the `n`th `List`.
#[derive(Default)]
pub(crate) struct Lists {
    /// How many `List`s were queued.
    pub(crate) asked: AtomicU64,
    /// How many answers the reader has read.
    pub(crate) answered: AtomicU64,
}

impl Loss {
    fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    /// The link has ended, `why`: marks it lost and, the first time and unless the server is stopping, logs it at
    /// `warn` and tells the router.
    fn report(&self, why: &str) {
        if self.lost.swap(true, Ordering::AcqRel) {
            return;
        }
        if self.ending.load(Ordering::Acquire) {
            tracing::info!(why, "the keeper link ended while the server stops");
        } else {
            tracing::warn!(
                why,
                "the keeper link ended: terminals will not outlive a crash of this server"
            );
            (self.notify)();
        }
    }
}

/// The link's sends in order: what waits for the writer, shared by the callers and the writer.
struct Backlog {
    /// The messages queued for the writer plus the one it is sending: 0 only once the kernel has taken every message
    /// queued. A caller sends directly only while it is 0 and holds this lock while it does, so no send overtakes
    /// another.
    count: Mutex<usize>,
    /// Notified each time the writer has sent a message and lowered the count.
    sent: Condvar,
    /// The socket to the keeper.
    stream: Arc<SeqStream>,
}

impl Backlog {
    fn count(&self) -> MutexGuard<'_, usize> {
        // A count is whole whenever a panic could have poisoned it.
        self.count.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The writer's queue, as both threads' callers use it.
#[derive(Clone)]
struct Queue {
    out: Sender<Out>,
    /// The version the link speaks: a message is sent only if this version has it.
    proto: u32,
    loss: Arc<Loss>,
    backlog: Arc<Backlog>,
    /// The most messages the backlog holds (`cap::queue_cap`).
    cap: usize,
}

impl Queue {
    /// Sends `msg` with `fds`, unless the link has ended or its version does not have `msg`. With nothing in the
    /// backlog it is sent here and now, without waiting: once this returns the keeper's socket holds it, so it is the
    /// keeper's even if this process is killed next. Otherwise, or when the socket is full, it joins the backlog for
    /// the writer, behind everything sent before. A failed send, or a backlog already at its cap, ends the link; it
    /// ends under the lock, so no caller sends after it (`notify` does not block).
    fn send(&self, msg: ToKeeper, fds: Vec<OwnedFd>) {
        if self.loss.is_lost() {
            return;
        }
        if msg.since() > self.proto {
            tracing::debug!(
                msg = msg.name(),
                proto = self.proto,
                "not sent: the keeper's version does not have it"
            );
            return;
        }
        let mut count = self.backlog.count();
        if *count == 0 {
            let borrowed: Vec<BorrowedFd<'_>> = fds.iter().map(AsFd::as_fd).collect();
            match try_send(&self.backlog.stream, &msg, &borrowed) {
                Ok(true) => return,
                Ok(false) => {}
                Err(e) => {
                    fail(&self.backlog.stream, &self.loss, &msg, &e);
                    return;
                }
            }
        } else if *count >= self.cap {
            end(
                &self.backlog.stream,
                &self.loss,
                &format!(
                    "the keeper stopped reading: {} messages wait to be sent",
                    self.cap
                ),
            );
            // A flush waiting on the count wakes to see the loss.
            self.backlog.sent.notify_all();
            return;
        }
        *count += 1;
        // Queued under the lock, so the queue's order is the order counted. The writer stops only once the link has
        // ended; what it never sends is dropped with the queue.
        let _ = self.out.send(Out { msg, fds });
    }

    /// The messages queued for the writer plus the one it is sending.
    #[cfg(test)]
    pub(super) fn backlog(&self) -> usize {
        *self.backlog.count()
    }
}

/// The connection to the keeper: the [`TerminalKeeper`] of a server the keeper started.
pub(crate) struct KeeperLink {
    queue: Queue,
    orphans: Receiver<OrphanNews>,
    takeover: Arc<Takeover>,
    /// A wake-up after an answer to a `List` was read (at most one waits): [`lists`](Self::lists) says which.
    handled: Receiver<()>,
    /// The `List`s asked and answered.
    lists: Arc<Lists>,
    /// The keeper's answers to `TakeOver`.
    answers: Receiver<TakeOverAnswer>,
}

impl KeeperLink {
    /// Starts the link's threads on `stream`, which the keeper has welcomed in version `proto`, its backlog holding at
    /// most `cap` messages (`cap::queue_cap`).
    fn start(
        stream: SeqStream,
        proto: u32,
        cap: usize,
        notify: impl Fn() + Send + Sync + 'static,
        handoff: impl Fn(Vec<u8>, OwnedFd) + Send + Sync + 'static,
        late: impl Fn(Orphan) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let stream = Arc::new(stream);
        // Bounded by the backlog's count, which never passes `cap`.
        let (out, queued) = unbounded();
        let (orphans_tx, orphans) = unbounded();
        let (handled_tx, handled) = bounded(1);
        let (answers_tx, answers) = unbounded();
        let loss = Arc::new(Loss {
            lost: AtomicBool::new(false),
            ending: AtomicBool::new(false),
            notify: Box::new(notify),
        });
        let backlog = Arc::new(Backlog {
            count: Mutex::new(0),
            sent: Condvar::new(),
            stream: Arc::clone(&stream),
        });
        let queue = Queue {
            out,
            proto,
            loss: Arc::clone(&loss),
            backlog: Arc::clone(&backlog),
            cap,
        };
        let takeover = Arc::new(Takeover {
            late: Mutex::new(Late::Taking),
            hand: Box::new(late),
        });
        let lists = Arc::new(Lists::default());
        let link = Self {
            queue: queue.clone(),
            orphans,
            takeover: Arc::clone(&takeover),
            handled,
            lists: Arc::clone(&lists),
            answers,
        };
        let writer_loss = Arc::clone(&loss);
        thread::Builder::new()
            .name("jetty-keeper-link-write".into())
            .spawn(move || write_loop(&backlog, &queued, &writer_loss))?;
        let reader = Reader {
            stream,
            orphans: orphans_tx,
            takeover,
            queue,
            handled: handled_tx,
            answers: answers_tx,
            exits: HashMap::new(),
            loss,
            handoff: Box::new(handoff),
            lists,
        };
        thread::Builder::new()
            .name("jetty-keeper-link-read".into())
            .spawn(move || reader.run())?;
        Ok(link)
    }

    /// Whether the link has ended.
    fn is_lost(&self) -> bool {
        self.queue.loss.is_lost()
    }

    /// Sends or queues `msg` with `fds` ([`Queue::send`]).
    fn queue(&self, msg: ToKeeper, fds: Vec<OwnedFd>) {
        self.queue.send(msg, fds);
    }

    /// Sends a `List`, at once or behind the backlog ([`Queue::send`] keeps the order); its number `n` among the
    /// `List`s asked. Once `n` answers have been read, the keeper has handled everything this thread sent before: at
    /// most `n - 1` `List`s were counted before this one, so at most `n - 1` can have been sent before it, and the
    /// `n`th one sent came after what this thread sent.
    fn ask_list(&self) -> u64 {
        let n = self.lists.asked.fetch_add(1, Ordering::AcqRel) + 1;
        self.queue(ToKeeper::List, Vec::new());
        n
    }

    /// The server is stopping, every terminal closed: waits up to `wait` until the keeper has handled everything
    /// sent before, so that when this process exits the keeper holds nothing for it and does not restart it. It
    /// asks for the list of terminals held, which the keeper answers in order, and waits for the answer to that
    /// `List`, not to one asked before. From now on the keeper going is not reported. `false` if the keeper did not
    /// answer in time, or is gone.
    pub(crate) fn finish(&self, wait: Duration) -> bool {
        self.queue.loss.ending.store(true, Ordering::Release);
        if self.is_lost() {
            return false;
        }
        let mine = self.ask_list();
        let deadline = Instant::now() + wait;
        loop {
            if self.lists.answered.load(Ordering::Acquire) >= mine {
                return true;
            }
            match self.handled.recv_deadline(deadline) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => {
                    tracing::warn!(?wait, "the keeper did not confirm the last closes in time");
                    return false;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return self.lists.answered.load(Ordering::Acquire) >= mine;
                }
            }
        }
    }

    /// The server leaves its terminals to the keeper and is about to exit at once: waits up to `wait` until the
    /// backlog is written, so a `Register` still queued is in the keeper's socket before the process ends (the kernel
    /// holds it, with its descriptors, whatever happens to this process next). It does not wait for the keeper to
    /// handle anything, and it does not mark the link ending (the keeper going stays reported). `true` if nothing
    /// waits to be written (at once, with no backlog); `false` if the link is lost, which it returns at once, since
    /// a lost link's backlog is never written, or if `wait` passed first.
    pub(crate) fn flush(&self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        let backlog = &self.queue.backlog;
        let mut count = backlog.count();
        loop {
            if self.is_lost() {
                return false;
            }
            if *count == 0 {
                return true;
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            count = backlog
                .sent
                .wait_timeout(count, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// [`flush`](Self::flush) for [`FLUSH_WAIT`], as the server exits leaving its terminals to the keeper. When the
    /// backlog was not all written (the link was lost, or the wait passed), says so at `warn`: what it held never
    /// reaches the keeper, a terminal registered last included.
    pub(crate) fn flush_before_exit(&self) {
        if !self.flush(FLUSH_WAIT) {
            tracing::warn!(
                wait = ?FLUSH_WAIT,
                lost = self.is_lost(),
                "the keeper link's backlog was not all written before the exit (the link was lost, or the wait passed)"
            );
        }
    }

    /// As an upgrade's new server, asks the keeper to pair this server with the running one (`TakeOver`), each
    /// window to relaunch as `client`, and waits up to `wait` for the answer.
    pub(crate) fn take_over(&self, client: Vec<u8>, wait: Duration) -> TakeOverAnswer {
        let ask = ToKeeper::TakeOver { client };
        if self.is_lost() {
            return TakeOverAnswer::Refused("the keeper is gone".to_owned());
        }
        if ask.since() > self.queue.proto {
            return TakeOverAnswer::Refused(format!(
                "the keeper (protocol {}) brokers no upgrade",
                self.queue.proto
            ));
        }
        self.queue(ask, Vec::new());
        match self.answers.recv_timeout(wait) {
            Ok(answer) => answer,
            Err(RecvTimeoutError::Timeout) => {
                TakeOverAnswer::Refused(format!("the keeper did not answer within {wait:?}"))
            }
            Err(RecvTimeoutError::Disconnected) => {
                TakeOverAnswer::Refused("the keeper is gone".to_owned())
            }
        }
    }
}

impl TerminalKeeper for KeeperLink {
    fn register(&self, id: TerminalId, pid: u32, (master, pidfd): (OwnedFd, OwnedFd)) {
        let terminal = jetty_protocol::TerminalId(id.get());
        self.queue(ToKeeper::Register { terminal, pid }, vec![master, pidfd]);
        #[cfg(feature = "test-hooks")]
        jetty_server_app::test_hooks::kill_after_register();
    }

    fn close(&self, id: TerminalId) {
        let terminal = jetty_protocol::TerminalId(id.get());
        self.queue(ToKeeper::Close { terminal }, Vec::new());
    }

    fn take_orphans(&self) -> TakenOrphans {
        self.take_orphans_by(Instant::now() + ORPHANS_WAIT)
    }

    fn keeps(&self) -> bool {
        !self.is_lost()
    }

    fn take_terminals(&self, from: u32) -> Result<Vec<Orphan>, TakeIncomplete> {
        self.take_terminals_by(from, Instant::now() + ORPHANS_WAIT)
    }

    fn takeover_result(&self, ok: bool, text: &str) {
        self.queue(
            ToKeeper::TakeOverResult {
                ok,
                text: text.to_owned(),
            },
            Vec::new(),
        );
    }

    fn can_hand_over(&self, can: bool) {
        // Only a version that has it sends it (`Queue::send`).
        self.queue(
            ToKeeper::ServerInfo {
                takeover_proto: if can { TAKEOVER_PROTO } else { 0 },
                build: BUILD.to_owned(),
            },
            Vec::new(),
        );
    }
}

/// Sends every queued message until the link is dropped or a send fails ([`fail`]). It sends without the backlog's
/// lock, so a caller never waits for the keeper, and lowers the count only after the kernel has taken the message.
fn write_loop(backlog: &Backlog, queued: &Receiver<Out>, loss: &Loss) {
    for Out { msg, fds } in queued {
        #[cfg(feature = "test-hooks")]
        jetty_server_app::test_hooks::park_if_killing();
        let borrowed: Vec<BorrowedFd<'_>> = fds.iter().map(AsFd::as_fd).collect();
        if let Err(e) = send(&backlog.stream, &msg, &borrowed) {
            fail(&backlog.stream, loss, &msg, &e);
            // Under the lock, so a flush between its check of the loss and its wait does not miss the wake.
            drop(backlog.count());
            backlog.sent.notify_all();
            return;
        }
        drop(fds);
        *backlog.count() -= 1;
        backlog.sent.notify_all();
    }
}

/// Sends `msg` with `fds` as one packet if the socket takes it now: `false` when it is full.
///
/// # Errors
/// The message cannot be encoded, or the send failed.
fn try_send(stream: &SeqStream, msg: &ToKeeper, fds: &[BorrowedFd<'_>]) -> anyhow::Result<bool> {
    let bytes = encode(msg)?;
    try_send_with_fds(stream, &bytes, fds).context("send to the keeper")
}

/// Sending `msg` failed with `e`: ends the link ([`end`]).
fn fail(stream: &SeqStream, loss: &Loss, msg: &ToKeeper, e: &anyhow::Error) {
    end(
        stream,
        loss,
        &format!("sending {} failed: {e:#}", msg.name()),
    );
}

/// Ends the link, `why`: reported lost and the connection shut down, so the reader ends too and the keeper reads its
/// end. A link never lives on with its closes dropped unsent.
fn end(stream: &SeqStream, loss: &Loss, why: &str) {
    loss.report(why);
    // Already shut down by the peer is fine: the reader ends either way.
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

mod cap;
mod read;
mod take;

use cap::queue_cap;
use read::{Reader, Received, recv};
use take::{Late, OrphanNews, Takeover};

#[cfg(test)]
mod tests;
