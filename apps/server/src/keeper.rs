//! The server's half of the keeper (ADR-0037, #372), Linux only. A server the keeper started (`--keeper`) connects
//! to it as a server ([`connect`]) and is the [`TerminalKeeper`] the router registers and closes terminals with
//! ([`KeeperLink`]). The starter's half, which asks the keeper to start a server, is `daemon::keeper`.
//!
//! Nothing here blocks the router: [`KeeperLink::register`] and [`KeeperLink::close`] only queue. Two threads own
//! the socket (ADR-0011): `jetty-keeper-link-write` sends what is queued, and `jetty-keeper-link-read` takes what
//! the keeper says: orphans and the end of their list for [`KeeperLink::take_orphans`], an orphan's exit code for
//! that orphan's `exit` receiver, the answers to `List` (the terminals other servers hold, for the router's Overview,
//! and the one [`KeeperLink::finish`] waits for), and the end of the connection. An
//! orphan that comes once `take_orphans` has returned is closed in the keeper (logged at `warn`): no window would
//! ever show it.
//!
//! The link speaks the lower of the keeper's version and its own (`Welcome`), and sends only messages that version
//! has. A packet it cannot read (a newer keeper's message, say) is skipped with a `warn`. When the router knows
//! whether the server can hand itself over ([`TerminalKeeper::can_hand_over`]), the link says which takeover protocol
//! and build it is (`ServerInfo`; protocol 0 when it cannot), so a newer build offers an upgrade only for a server
//! that can; the keeper's `HandoffRequested` (an upgrade's channel to the new server) goes to the router.
//!
//! When the keeper goes while the server runs, or a send to it fails, the link logs it at `warn`, reports it once
//! (the router tells every window open then) and shuts the connection down; from then on
//! every call does nothing. The server runs on, its terminals no longer protected from a crash; a later keeper is
//! not used, since it would not be the server's parent.

use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use jetty_core::TerminalId;
use jetty_platform::{
    SeqStream, keeper_socket_in, own_euid, send_with_fds, seq_connect_at, wait_readable,
};
use jetty_protocol::handoff::TAKEOVER_PROTO;
use jetty_protocol::keeper::{FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, encode};
use jetty_server::{KeeperEvents, OlderTerminal, Orphan, TakeIncomplete, TerminalKeeper};

/// How long the server waits for the keeper's `Welcome`.
pub(crate) const HELLO_WAIT: Duration = Duration::from_secs(2);
/// How long [`TerminalKeeper::take_orphans`] waits for the keeper's `OrphansDone`: the link's one bounded wait, called
/// once, as the server starts, before the router runs.
pub(crate) const ORPHANS_WAIT: Duration = Duration::from_secs(2);
/// How long a stopping server waits for the keeper to have handled its last closes ([`KeeperLink::finish`]).
pub(crate) const FINISH_WAIT: Duration = Duration::from_secs(1);
/// How long an upgrade's new server waits for the keeper's answer to `TakeOver`: the keeper answers at once.
pub(crate) const TAKE_OVER_WAIT: Duration = Duration::from_secs(2);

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
/// `Welcome`, then starts the link's threads. `lost` is called, once, if the keeper goes (or a send to it fails) while the
/// server runs; `handoff` with each `HandoffRequested`: the newer client's path and this server's end of the channel
/// to the new server (ADR-0037); `older` with each answer to a `List`: the terminals the keeper holds for other
/// servers than this process, each with its program's command line.
///
/// # Errors
/// Nothing listens there, the listener runs as another user, the keeper refused (another protocol), closed the
/// connection (this process is not a server it started) or did not answer in time, or the link's threads could
/// not start.
pub(crate) fn connect(
    socket: &Path,
    lost: impl Fn() + Send + Sync + 'static,
    handoff: impl Fn(Vec<u8>, OwnedFd) + Send + Sync + 'static,
    older: impl Fn(Vec<OlderTerminal>) + Send + Sync + 'static,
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
    KeeperLink::start(stream, proto, lost, handoff, older)
        .context("start the keeper link's threads")
}

/// This server's build, as `ServerInfo` says it.
const BUILD: &str = env!("CARGO_PKG_VERSION");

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
    let lists = events.clone();
    let older = move |terminals: Vec<OlderTerminal>| lists.older(terminals);
    match connect(
        &keeper_socket_in(runtime),
        move || events.lost(),
        handoff,
        older,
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

/// What the reader hands [`TerminalKeeper::take_orphans`].
enum OrphanNews {
    One(Orphan),
    Done,
}

/// The end of the link, shared by its two threads: reported once, by whichever sees it first.
struct Loss {
    /// The link has ended: every call does nothing.
    lost: AtomicBool,
    /// The server is stopping: the keeper going is no news.
    ending: AtomicBool,
    /// Tells the router the keeper is gone, so it tells every window.
    notify: Box<dyn Fn() + Send + Sync>,
}

/// Hands the router a `HandoffRequested`: the newer client's path and this server's end of the channel.
pub(crate) type Handoff = Box<dyn Fn(Vec<u8>, OwnedFd) + Send + Sync>;

/// Hands the router the terminals the keeper holds for other servers, from an answer to a `List`.
pub(crate) type Older = Box<dyn Fn(Vec<OlderTerminal>) + Send + Sync>;

/// The answers to `List`, counted in order on both sides: the keeper answers each `List` with one `Held`, in the
/// order asked, so the `n`th answer read means the keeper has handled everything sent before the `n`th `List`.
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

/// The writer's queue, as both threads' callers use it.
#[derive(Clone)]
struct Queue {
    out: Sender<Out>,
    /// The version the link speaks: a message is sent only if this version has it.
    proto: u32,
    loss: Arc<Loss>,
}

impl Queue {
    /// Queues `msg` with `fds`, unless the link has ended or its version does not have `msg`.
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
        // The writer stops only once the link has ended; what it never sends is dropped with the queue.
        let _ = self.out.send(Out { msg, fds });
    }

    /// An orphan that came once a take had returned, handled as `late` says ([`close_late`](Self::close_late), or
    /// only its copies here dropped).
    fn late(&self, late: Late, orphan: Orphan) {
        if late == Late::Drop {
            tracing::debug!(
                terminal = orphan.id.get(),
                "an orphan came after an incomplete take; left with the keeper"
            );
            return;
        }
        self.close_late(orphan);
    }

    /// Closes in the keeper an orphan that came once [`KeeperLink::take_orphans`] had returned: nothing will take
    /// it over, so its copies here are dropped and the keeper's closed, and its program gets its hangup instead of
    /// running unseen.
    #[allow(clippy::needless_pass_by_value)] // owned so that its copies drop here
    fn close_late(&self, orphan: Orphan) {
        tracing::warn!(
            terminal = orphan.id.get(),
            pid = orphan.pid,
            "an orphan came after the takeover; closed it"
        );
        let terminal = jetty_protocol::TerminalId(orphan.id.get());
        self.send(ToKeeper::Close { terminal }, Vec::new());
    }
}

/// What becomes of an orphan the reader receives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Late {
    /// No take has returned yet: it is handed over.
    Taking,
    /// A take returned: it is closed in the keeper, since nothing will take it over ([`Queue::close_late`]).
    Close,
    /// An upgrade's take returned incomplete, so the upgrade aborts and the keeper gives the terminals back to the
    /// older server: only this process's copies are dropped, the keeper keeps holding it.
    Drop,
}

/// Where the reader hands the orphans over, until a take ([`KeeperLink::take_orphans`],
/// [`TerminalKeeper::take_terminals`]) has returned; from then on what comes is closed or dropped (`Late`). Both
/// sides decide under its lock, so none is left in the channel unread.
struct Takeover {
    late: Mutex<Late>,
}

impl Takeover {
    /// Runs `f` with what becomes of a late orphan, under the lock.
    fn with<R>(&self, f: impl FnOnce(&mut Late) -> R) -> R {
        // A panic while held leaves only a plain value, which is whole.
        f(&mut self.late.lock().unwrap_or_else(PoisonError::into_inner))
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
    /// Starts the link's threads on `stream`, which the keeper has welcomed in version `proto`.
    fn start(
        stream: SeqStream,
        proto: u32,
        notify: impl Fn() + Send + Sync + 'static,
        handoff: impl Fn(Vec<u8>, OwnedFd) + Send + Sync + 'static,
        older: impl Fn(Vec<OlderTerminal>) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let stream = Arc::new(stream);
        let (out, queued) = unbounded();
        let (orphans_tx, orphans) = unbounded();
        let (handled_tx, handled) = bounded(1);
        let (answers_tx, answers) = unbounded();
        let loss = Arc::new(Loss {
            lost: AtomicBool::new(false),
            ending: AtomicBool::new(false),
            notify: Box::new(notify),
        });
        let queue = Queue {
            out,
            proto,
            loss: Arc::clone(&loss),
        };
        let takeover = Arc::new(Takeover {
            late: Mutex::new(Late::Taking),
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
        let writes = Arc::clone(&stream);
        let writer_loss = Arc::clone(&loss);
        thread::Builder::new()
            .name("jetty-keeper-link-write".into())
            .spawn(move || write_loop(&writes, &queued, &writer_loss))?;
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
            older: Box::new(older),
            own: std::process::id(),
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

    /// Queues `msg` with `fds`, unless the link has ended or its version does not have `msg`.
    fn queue(&self, msg: ToKeeper, fds: Vec<OwnedFd>) {
        self.queue.send(msg, fds);
    }

    /// Queues a `List`; its number `n` among the `List`s asked. Once `n` answers have been read, the keeper has
    /// handled everything this thread queued before: at most `n - 1` `List`s were counted before this one, so at
    /// most `n - 1` can have been queued before it, and the `n`th one queued came after what this thread queued.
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

    /// [`TerminalKeeper::take_orphans`], waiting until `deadline`: what came by then, the list ended or not. Once
    /// it returns, an orphan that comes later is closed in the keeper, never taken over ([`Queue::close_late`]).
    fn take_orphans_by(&self, deadline: Instant) -> Vec<Orphan> {
        let (taken, _whole) = self.wait_for_orphans(ToKeeper::TakeOrphans, deadline);
        self.stop_taking(Late::Close);
        taken
    }

    /// [`TerminalKeeper::take_terminals`], waiting until `deadline`. Once it returns, an orphan that comes later is
    /// closed in the keeper; after an incomplete list it is only dropped here: the upgrade aborts, and the keeper
    /// gives the terminals back to the older server.
    fn take_terminals_by(
        &self,
        from: u32,
        deadline: Instant,
    ) -> Result<Vec<Orphan>, TakeIncomplete> {
        match self.wait_for_orphans(ToKeeper::TakeTerminals { from }, deadline) {
            (taken, Ok(())) => {
                self.stop_taking(Late::Close);
                Ok(taken)
            }
            (_partial, Err(why)) => {
                self.stop_taking(Late::Drop);
                Err(TakeIncomplete(why))
            }
        }
    }

    /// A take returned: from now on a late orphan is handled as `late` says, those already in the channel too.
    fn stop_taking(&self, late: Late) {
        self.takeover.with(|now| {
            *now = late;
            for news in self.orphans.try_iter() {
                if let OrphanNews::One(orphan) = news {
                    self.queue.late(late, orphan);
                }
            }
        });
    }

    /// The orphans `ask` brings by `deadline`, or by the keeper's `OrphansDone`; `Err` says why the list is not
    /// known to be whole (no `OrphansDone` by `deadline`, the keeper gone).
    fn wait_for_orphans(
        &self,
        ask: ToKeeper,
        deadline: Instant,
    ) -> (Vec<Orphan>, Result<(), String>) {
        let mut taken = Vec::new();
        if self.is_lost() {
            return (taken, Err("the keeper is gone".to_owned()));
        }
        self.queue(ask, Vec::new());
        loop {
            match self.orphans.recv_deadline(deadline) {
                Ok(OrphanNews::One(orphan)) => taken.push(orphan),
                Ok(OrphanNews::Done) => return (taken, Ok(())),
                Err(RecvTimeoutError::Disconnected) => {
                    return (
                        taken,
                        Err("the keeper went before the list ended".to_owned()),
                    );
                }
                Err(RecvTimeoutError::Timeout) => {
                    tracing::warn!(
                        taken = taken.len(),
                        "the keeper did not finish listing the orphans in time"
                    );
                    return (
                        taken,
                        Err("the keeper did not end the list in time".to_owned()),
                    );
                }
            }
        }
    }
}

impl TerminalKeeper for KeeperLink {
    fn register(&self, id: TerminalId, pid: u32, (master, pidfd): (OwnedFd, OwnedFd)) {
        let terminal = jetty_protocol::TerminalId(id.get());
        self.queue(ToKeeper::Register { terminal, pid }, vec![master, pidfd]);
    }

    fn close(&self, id: TerminalId) {
        let terminal = jetty_protocol::TerminalId(id.get());
        self.queue(ToKeeper::Close { terminal }, Vec::new());
    }

    fn take_orphans(&self) -> Vec<Orphan> {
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

    fn list_older(&self) {
        let _ = self.ask_list();
    }

    fn end_older(&self, server: u32, terminal: TerminalId) {
        let terminal = jetty_protocol::TerminalId(terminal.get());
        self.queue(ToKeeper::End { server, terminal }, Vec::new());
    }
}

/// Sends every queued message until the link is dropped or a send fails. A failed send ends the link: it is
/// reported lost and the connection shut down, so the reader ends too and the keeper reads its end. A link never
/// lives on with its closes dropped unsent.
fn write_loop(stream: &SeqStream, queued: &Receiver<Out>, loss: &Loss) {
    for Out { msg, fds } in queued {
        let borrowed: Vec<BorrowedFd<'_>> = fds.iter().map(AsFd::as_fd).collect();
        if let Err(e) = send(stream, &msg, &borrowed) {
            loss.report(&format!("sending {} failed: {e:#}", msg.name()));
            // Already shut down by the peer is fine: the reader ends either way.
            let _ = stream.shutdown(std::net::Shutdown::Both);
            return;
        }
    }
}

mod read;

use read::{Reader, Received, recv};

#[cfg(test)]
mod tests;
