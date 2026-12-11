//! The server's half of the keeper (ADR-0037, #372), Linux only. A server the keeper started (`--keeper`) connects
//! to it as a server ([`connect`]) and is the [`TerminalKeeper`] the router registers and closes terminals with
//! ([`KeeperLink`]). The starter's half, which asks the keeper to start a server, is `daemon::keeper`.
//!
//! Nothing here blocks the router: [`KeeperLink::register`] and [`KeeperLink::close`] only queue. Two threads own
//! the socket (ADR-0011): `jetty-keeper-link-write` sends what is queued, and `jetty-keeper-link-read` takes what
//! the keeper says: orphans and the end of their list for [`KeeperLink::take_orphans`], an orphan's exit code for
//! that orphan's `exit` receiver, the answer [`KeeperLink::finish`] waits for, and the end of the connection.
//!
//! The link speaks the lower of the keeper's version and its own (`Welcome`), and sends only messages that version
//! has. A packet it cannot read (a newer keeper's message, say) is skipped with a `warn`.
//!
//! When the keeper goes while the server runs, or a send to it fails, the link logs it at `warn`, reports it once
//! (decision 7 of the keeper plan: the router tells every window) and shuts the connection down; from then on
//! every call does nothing. The server runs on, its terminals no longer protected from a crash; a later keeper is
//! not used, since it would not be the server's parent.

use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use jetty_core::TerminalId;
use jetty_platform::{
    SeqStream, keeper_socket_in, own_euid, recv_with_fds, send_with_fds, seq_connect_at,
    wait_readable,
};
use jetty_protocol::keeper::{
    FromKeeper, KEEPER_MAX_FDS, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
};
use jetty_server::{KeeperEvents, Orphan, TerminalKeeper};

/// How long the server waits for the keeper's `Welcome`.
pub(crate) const HELLO_WAIT: Duration = Duration::from_secs(2);
/// How long [`TerminalKeeper::take_orphans`] waits for the keeper's `OrphansDone` (R6 of the keeper plan: it is
/// called once, as the server starts, before the router runs).
pub(crate) const ORPHANS_WAIT: Duration = Duration::from_secs(2);
/// How long a stopping server waits for the keeper to have handled its last closes ([`KeeperLink::finish`]).
pub(crate) const FINISH_WAIT: Duration = Duration::from_secs(1);

/// Connects to the keeper listening at `socket`, says `Hello` as a server and waits up to [`HELLO_WAIT`] for its
/// `Welcome`, then starts the link's threads. `lost` is called, once, if the keeper goes (or a send to it fails)
/// while the server runs.
///
/// # Errors
/// Nothing listens there, the listener runs as another user, the keeper refused (another protocol), closed the
/// connection (this process is not a server it started) or did not answer in time, or the link's threads could
/// not start.
pub(crate) fn connect(
    socket: &Path,
    lost: impl Fn() + Send + Sync + 'static,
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
    KeeperLink::start(stream, proto, lost).context("start the keeper link's threads")
}

/// The keeper link of a server the keeper started (`wanted`, from `--keeper`): connected to the keeper's socket in
/// `runtime`, reporting its loss through `events`. `None` without `--keeper`, and when the connection fails, which
/// is logged at `warn`: the server then runs without a keeper, its terminals unprotected from a crash.
pub(crate) fn link(wanted: bool, runtime: &Path, events: KeeperEvents) -> Option<Arc<KeeperLink>> {
    if !wanted {
        return None;
    }
    match connect(&keeper_socket_in(runtime), move || events.lost()) {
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

/// What one receive from the keeper came to.
enum Received {
    /// A message and its descriptors.
    Msg(FromKeeper, Vec<OwnedFd>),
    /// A packet that is not one message this server knows, or that carries another number of descriptors than its
    /// message says (or more than any does): skipped, its descriptors closed.
    Skipped(String),
    /// The keeper has closed.
    Closed,
}

/// Receives the keeper's next packet, waiting for it, and reads it.
///
/// # Errors
/// The receive failed: the connection cannot go on.
fn recv(stream: &SeqStream, buf: &mut [u8]) -> anyhow::Result<Received> {
    let (n, fds) = match recv_with_fds(stream, buf, KEEPER_MAX_FDS) {
        Ok(got) => got,
        // Too long or too many descriptors: the packet is consumed and its descriptors closed.
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            return Ok(Received::Skipped(e.to_string()));
        }
        Err(e) => return Err(e).context("receive from the keeper"),
    };
    if n == 0 && fds.is_empty() {
        return Ok(Received::Closed);
    }
    let msg: FromKeeper = match decode(&buf[..n]) {
        Ok(msg) => msg,
        Err(e) => return Ok(Received::Skipped(e.to_string())),
    };
    if fds.len() != msg.fd_count() {
        return Ok(Received::Skipped(format!(
            "{} carried {} descriptors, not {}",
            msg.name(),
            fds.len(),
            msg.fd_count()
        )));
    }
    Ok(Received::Msg(msg, fds))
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
    /// Tells the router (decision 7).
    notify: Box<dyn Fn() + Send + Sync>,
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

/// The connection to the keeper: the [`TerminalKeeper`] of a server the keeper started.
pub(crate) struct KeeperLink {
    /// The writer's queue.
    out: Sender<Out>,
    /// The version the link speaks: a message is sent only if this version has it.
    proto: u32,
    loss: Arc<Loss>,
    orphans: Receiver<OrphanNews>,
    /// One message per answer to a `List`: the keeper has handled everything sent before it.
    handled: Receiver<()>,
}

impl KeeperLink {
    /// Starts the link's threads on `stream`, which the keeper has welcomed in version `proto`.
    fn start(
        stream: SeqStream,
        proto: u32,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let stream = Arc::new(stream);
        let (out, queued) = unbounded();
        let (orphans_tx, orphans) = unbounded();
        let (handled_tx, handled) = bounded(1);
        let loss = Arc::new(Loss {
            lost: AtomicBool::new(false),
            ending: AtomicBool::new(false),
            notify: Box::new(notify),
        });
        let link = Self {
            out,
            proto,
            loss: Arc::clone(&loss),
            orphans,
            handled,
        };
        let writes = Arc::clone(&stream);
        let writer_loss = Arc::clone(&loss);
        thread::Builder::new()
            .name("jetty-keeper-link-write".into())
            .spawn(move || write_loop(&writes, &queued, &writer_loss))?;
        let reader = Reader {
            stream,
            orphans: orphans_tx,
            handled: handled_tx,
            exits: HashMap::new(),
            loss,
        };
        thread::Builder::new()
            .name("jetty-keeper-link-read".into())
            .spawn(move || reader.run())?;
        Ok(link)
    }

    /// Whether the link has ended.
    fn is_lost(&self) -> bool {
        self.loss.is_lost()
    }

    /// Queues `msg` with `fds`, unless the link has ended or its version does not have `msg`.
    fn queue(&self, msg: ToKeeper, fds: Vec<OwnedFd>) {
        if self.is_lost() {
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

    /// The server is stopping, every terminal closed: waits up to `wait` until the keeper has handled everything
    /// sent before, so that when this process exits the keeper holds nothing for it and does not restart it. It
    /// asks for the list of terminals held, which the keeper answers in order. From now on the keeper going is not
    /// reported. `false` if the keeper did not answer in time, or is gone.
    pub(crate) fn finish(&self, wait: Duration) -> bool {
        self.loss.ending.store(true, Ordering::Release);
        if self.is_lost() {
            return false;
        }
        self.queue(ToKeeper::List, Vec::new());
        match self.handled.recv_timeout(wait) {
            Ok(()) => true,
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!(?wait, "the keeper did not confirm the last closes in time");
                false
            }
            Err(RecvTimeoutError::Disconnected) => false,
        }
    }

    /// [`TerminalKeeper::take_orphans`], waiting until `deadline`.
    fn take_orphans_by(&self, deadline: Instant) -> Vec<Orphan> {
        let mut taken = Vec::new();
        if self.is_lost() {
            return taken;
        }
        self.queue(ToKeeper::TakeOrphans, Vec::new());
        loop {
            match self.orphans.recv_deadline(deadline) {
                Ok(OrphanNews::One(orphan)) => taken.push(orphan),
                // The list is done, or the keeper has gone.
                Ok(OrphanNews::Done) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    tracing::warn!(
                        taken = taken.len(),
                        "the keeper did not finish listing the orphans in time"
                    );
                    break;
                }
            }
        }
        taken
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

/// The reader thread's state.
struct Reader {
    stream: Arc<SeqStream>,
    orphans: Sender<OrphanNews>,
    handled: Sender<()>,
    /// The exit code senders of the orphans handed over, by terminal.
    exits: HashMap<jetty_protocol::TerminalId, Sender<Option<i32>>>,
    loss: Arc<Loss>,
}

impl Reader {
    /// Reads until the connection ends, skipping what it cannot read, then reports the link lost. Its senders drop
    /// on return: a wait for orphans ends, and each orphan's exit receiver disconnects.
    fn run(mut self) {
        let mut buf = vec![0u8; KEEPER_MAX_PACKET];
        let why = loop {
            match recv(&self.stream, &mut buf) {
                Ok(Received::Msg(msg, fds)) => self.on_msg(msg, fds),
                Ok(Received::Skipped(why)) => {
                    tracing::warn!(why, "skipped a packet from the keeper that cannot be read");
                }
                Ok(Received::Closed) => break "the keeper closed the connection".to_owned(),
                Err(e) => break format!("{e:#}"),
            }
        };
        self.loss.report(&why);
    }

    fn on_msg(&mut self, msg: FromKeeper, fds: Vec<OwnedFd>) {
        match msg {
            FromKeeper::Orphan { terminal, pid } => {
                let Ok([master, pidfd]) = <[OwnedFd; 2]>::try_from(fds) else {
                    // `recv` checked the count.
                    return;
                };
                let (exit_tx, exit) = bounded(1);
                self.exits.insert(terminal, exit_tx);
                let orphan = Orphan {
                    id: TerminalId::from(terminal.0),
                    pid,
                    master,
                    pidfd,
                    exit,
                };
                let _ = self.orphans.send(OrphanNews::One(orphan));
            }
            FromKeeper::OrphansDone => {
                let _ = self.orphans.send(OrphanNews::Done);
            }
            FromKeeper::Exited { terminal, code } => match self.exits.remove(&terminal) {
                Some(exit) => {
                    let _ = exit.send(code);
                }
                None => {
                    tracing::debug!(
                        terminal = terminal.0,
                        ?code,
                        "an exit for a terminal not taken over"
                    );
                }
            },
            FromKeeper::Held { .. } => {
                let _ = self.handled.try_send(());
            }
            other => tracing::debug!(msg = other.name(), "an unexpected message from the keeper"),
        }
    }
}

#[cfg(test)]
mod tests;
