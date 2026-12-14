//! The keeper's main thread: it owns the [`Table`] and the connections, and makes every decision. Its seams keep
//! it free of OS calls, so it is unit-tested: each connection's [`Link`] (an outbox), [`Processes`] (starting,
//! killing and reaping servers), [`Hold`] (what is held for a terminal), an upgrade's socketpair (`pair`), and the
//! clock, given to each handler as `now`.
//!
//! The file stays whole: an upgrade (`upgrade`) and a process's exit (`exits`) are their own modules, and what is
//! left is the seams' traits, the main loop and the dispatch of each message, which every handler shares.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, never, select};
use jetty_platform::{ChildExit, SeqStream, seq_pair};
use jetty_protocol::TerminalId;
use jetty_protocol::keeper::{FromKeeper, Role, ToKeeper};

use crate::Table;
use crate::conn::{Event, HELLO_WAIT, Link, Out};

mod exits;
mod upgrade;

pub use exits::{DECIDE_WAIT, UNCONNECTED_WAIT};
pub use upgrade::TAKEOVER_BOUND;

/// How long a keeper with nothing held and no server waits, after the last connection it saw, before it exits: a
/// keeper started for a start that never came, or whose only callers listed and left. Three hello waits, so a
/// connection accepted just before has said `Hello` (or been closed) well before it.
pub const IDLE_GRACE: Duration = HELLO_WAIT.saturating_mul(3);

/// What the keeper holds for a terminal. Dropping it releases what is held.
pub trait Hold {
    /// What is held for a terminal registered with these descriptors: its PTY master and a pidfd on its program.
    fn from_fds(master: OwnedFd, pidfd: OwnedFd) -> Self;
    /// Close-on-exec copies of the master and the pidfd, to hand to the server that takes the terminal over.
    ///
    /// # Errors
    /// A copy could not be made (out of descriptors, say).
    fn copies(&self) -> io::Result<[OwnedFd; 2]>;
    /// Whether the terminal's program has exited (reaped or not), as its pidfd says.
    fn has_exited(&self) -> bool;
}

/// How the keeper starts its servers and learns of its children's exits.
pub trait Processes {
    /// Starts a server with this command line, exactly the environment `env`, and its output appended to `log`;
    /// its pid.
    ///
    /// # Errors
    /// The server could not be started.
    fn spawn(
        &mut self,
        exe: &Path,
        args: &[OsString],
        env: &[(OsString, OsString)],
        log: &Path,
    ) -> io::Result<u32>;
    /// Reaps one child that has exited, never waiting: its pid and how it ended; `None` when none has.
    ///
    /// # Errors
    /// The reap failed.
    fn reap(&mut self) -> io::Result<Option<(u32, ChildExit)>>;
    /// Sends `SIGKILL` to server `pid`, a child of the keeper's not yet reaped (so its pid names no other process).
    ///
    /// # Errors
    /// The signal could not be sent.
    fn kill(&mut self, pid: u32) -> io::Result<()>;
}

/// A connection that said `Hello` and was accepted.
struct Conn {
    role: Role,
    pid: u32,
    out: Outbox,
    /// Disconnects once the connection's writer has stopped.
    flushed: Receiver<()>,
}

/// A connection's writer queue, and the version the connection speaks: a message is sent only if that version
/// has it (`since`).
#[derive(Clone)]
struct Outbox {
    out: Sender<Out>,
    proto: u32,
}

impl Outbox {
    /// Whether the connection's version has `msg`.
    fn speaks(&self, msg: &FromKeeper) -> bool {
        msg.since() <= self.proto
    }

    /// Queues `out`, unless the connection's version does not have its message (it is dropped, with its
    /// descriptors), or the writer has stopped.
    fn send(&self, out: Out) {
        if !self.speaks(&out.msg) {
            tracing::debug!(
                proto = self.proto,
                since = out.msg.since(),
                "not sent: the peer's version does not have it"
            );
            return;
        }
        let _ = self.out.send(out);
    }
}

/// Whether the main loop goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    /// It goes on.
    Go,
    /// The keeper has nothing left: it exits.
    Exit,
}

/// The main thread's state: the table and the connections.
pub struct Keeper<H, P> {
    table: Table<H>,
    procs: P,
    /// `SIGTERM`'s wake-ups.
    term: Receiver<()>,
    /// When the last event from a connection arrived (or the keeper started): the idle grace counts from it.
    last_seen: Instant,
    conns: HashMap<u64, Conn>,
    /// The latest server connection of each running server, by pid.
    server_conns: HashMap<u32, u64>,
    /// The starter connection that asked for each running server, by the server's pid.
    starters: HashMap<u32, u64>,
    /// Every connection accepted that has not ended, welcomed or not, and its process.
    open: HashMap<u64, u32>,
    /// The servers that have had a connection accepted (while they run, or until their exit is decided).
    connected: HashSet<u32>,
    /// The servers reaped whose exit is not decided yet, waiting for their connections' last messages
    /// (see `exits`).
    reaped: HashMap<u32, exits::Reaped>,
    /// The starter connection waiting for the upgrade in progress to end (`TakeOverDone`).
    takeover_starter: Option<u64>,
    /// When the upgrade in progress fails if it has not ended: its `TakeOver` plus [`TAKEOVER_BOUND`].
    takeover_deadline: Option<Instant>,
    /// Makes an upgrade's channel: [`seq_pair`], unless a test sets another.
    pair: fn() -> io::Result<(SeqStream, SeqStream)>,
}

impl<H: Hold, P: Processes> Keeper<H, P> {
    /// A keeper that holds nothing, started at `now`, starting servers through `procs`, with `SIGTERM`'s wake-ups
    /// on `term`.
    pub fn new(procs: P, term: Receiver<()>, now: Instant) -> Self {
        Self {
            table: Table::new(),
            procs,
            term,
            last_seen: now,
            conns: HashMap::new(),
            server_conns: HashMap::new(),
            starters: HashMap::new(),
            open: HashMap::new(),
            connected: HashSet::new(),
            reaped: HashMap::new(),
            takeover_starter: None,
            takeover_deadline: None,
            pair: seq_pair,
        }
    }

    /// Handles events, children's exits (a wake-up on `child`) and `SIGTERM` until the keeper has nothing left.
    pub fn run(&mut self, events: Receiver<Event>, child: &Receiver<()>) {
        let mut events = events;
        let term = self.term.clone();
        loop {
            // With nothing held and no server, the keeper exits once no connection has come for the
            // grace.
            let idle = if self.is_empty() {
                crossbeam_channel::at(self.last_seen + IDLE_GRACE)
            } else {
                never()
            };
            // A reaped server's exit is decided once its connections have ended, or at its wait.
            let decide = self
                .next_decision()
                .map_or_else(never, crossbeam_channel::at);
            // An upgrade fails at its bound.
            let takeover = self
                .next_takeover_deadline()
                .map_or_else(never, crossbeam_channel::at);
            let flow = select! {
                recv(events) -> event => if let Ok(event) = event {
                    self.on_event(event, Instant::now())
                } else {
                    // Only the accept thread's end: it never returns, so it panicked.
                    tracing::error!("the accept thread has stopped; no new connections");
                    events = never();
                    Flow::Go
                },
                recv(child) -> _ => self.reap(Instant::now()),
                recv(decide) -> _ => self.decide_due(Instant::now()),
                recv(takeover) -> _ => {
                    self.expire_takeover(Instant::now());
                    Flow::Go
                },
                recv(term) -> _ => self.on_term(),
                recv(idle) -> _ => {
                    tracing::info!("idle: nothing held, no server and no connection");
                    Flow::Exit
                },
            };
            if flow == Flow::Exit {
                return;
            }
        }
    }

    /// Lets every writer send what is queued, waiting for them until `deadline`.
    pub fn flush(self, deadline: Instant) {
        for (_, conn) in self.conns {
            let Conn { out, flushed, .. } = conn;
            drop(out);
            // Disconnected once the writer stops; a peer that does not read is left at the deadline.
            let _ = flushed.recv_deadline(deadline);
        }
    }

    fn send(&self, conn: u64, msg: FromKeeper) {
        if let Some(c) = self.conns.get(&conn) {
            c.out.send(Out::plain(msg));
        }
    }

    /// `SIGTERM` (logout): a server that exits from now on is not restarted. With no server running, nothing can
    /// take the terminals held over any more: every one is let go, and the keeper exits.
    pub fn on_term(&mut self) -> Flow {
        tracing::info!("SIGTERM: a server that exits from now on is not restarted");
        self.table.stop_restarts();
        let released = self.table.release_if_stopped();
        if released > 0 {
            tracing::info!(
                terminals = released,
                "no server runs: let go of every terminal held"
            );
        }
        self.exit_if_empty()
    }

    /// Handles what a connection or the accept thread said, at `now`.
    pub fn on_event(&mut self, event: Event, now: Instant) -> Flow {
        self.last_seen = now;
        match event {
            Event::Accepted { conn, pid } => {
                self.open.insert(conn, pid);
                if self.table.is_server(pid) {
                    self.connected.insert(pid);
                }
                Flow::Go
            }
            Event::Hello {
                conn,
                proto,
                role,
                pid,
                link,
                verdict,
            } => {
                let accepted = role == Role::Starter || self.table.is_server(pid);
                if accepted {
                    let Link { out, flushed } = link;
                    let out = Outbox { out, proto };
                    out.send(Out::plain(FromKeeper::Welcome { proto }));
                    if role == Role::Server {
                        self.server_conns.insert(pid, conn);
                    }
                    let c = Conn {
                        role,
                        pid,
                        out,
                        flushed,
                    };
                    self.conns.insert(conn, c);
                    tracing::info!(conn, pid, proto, ?role, "connected");
                } else {
                    tracing::warn!(
                        conn,
                        pid,
                        "a server hello from a process the keeper did not start; closing"
                    );
                }
                let _ = verdict.send(accepted);
                Flow::Go
            }
            Event::Msg { conn, msg, fds } => self.on_msg(conn, msg, fds, now),
            Event::Gone { conn } => {
                self.open.remove(&conn);
                let Some(c) = self.conns.remove(&conn) else {
                    // Never welcomed: only a reaped server's last connection may have been waited for.
                    return self.decide_due(now);
                };
                tracing::info!(conn, pid = c.pid, role = ?c.role, "disconnected");
                if self.server_conns.get(&c.pid) == Some(&conn) {
                    self.server_conns.remove(&c.pid);
                }
                self.starters.retain(|_, &mut starter| starter != conn);
                if self.decide_due(now) == Flow::Exit {
                    return Flow::Exit;
                }
                // The last caller of a keeper with nothing to do has gone.
                if self.conns.is_empty() {
                    self.exit_if_empty()
                } else {
                    Flow::Go
                }
            }
        }
    }

    fn on_msg(&mut self, conn: u64, msg: ToKeeper, fds: Vec<OwnedFd>, now: Instant) -> Flow {
        let Some(c) = self.conns.get(&conn) else {
            return Flow::Go;
        };
        let peer = c.pid;
        let out = c.out.clone();
        let from_server = !matches!(
            msg,
            ToKeeper::Hello { .. }
                | ToKeeper::StartServer { .. }
                | ToKeeper::List
                | ToKeeper::ListServers
        );
        if from_server && !self.table.is_server(peer) {
            // A reaped server's exit is decided only once its connections have ended, so every message it sent
            // before dying is applied first. This one came after that decision's wait ran out: what it carries
            // (its descriptors) is dropped.
            tracing::warn!(
                conn,
                pid = peer,
                msg = msg.name(),
                "from a server whose exit was decided; ignored"
            );
            return Flow::Go;
        }
        match msg {
            ToKeeper::StartServer {
                exe,
                args,
                env,
                log,
            } => return self.start_server(conn, exe, args, env, log),
            ToKeeper::Register { terminal, pid } => self.register(conn, peer, terminal, pid, fds),
            ToKeeper::Close { terminal } => {
                if self.table.close(peer, terminal).is_some() {
                    tracing::debug!(server = peer, terminal = terminal.0, "closed a terminal");
                } else {
                    tracing::debug!(
                        server = peer,
                        terminal = terminal.0,
                        "close of a terminal not held for it"
                    );
                }
            }
            ToKeeper::TakeOrphans => {
                let taken = self.table.take_orphans(peer);
                // A terminal whose copies fail is let go: nothing would ever show one held for no server.
                for terminal in send_copies(&out, peer, taken) {
                    self.table.close(peer, terminal);
                    tracing::warn!(
                        server = peer,
                        terminal = terminal.0,
                        "a terminal that could not be handed over was let go"
                    );
                }
                out.send(Out::plain(FromKeeper::OrphansDone));
            }
            ToKeeper::List => {
                out.send(Out::plain(FromKeeper::Held {
                    terminals: self.table.held(),
                }));
            }
            ToKeeper::ServerInfo {
                takeover_proto,
                build,
            } => self.server_info(peer, takeover_proto, build),
            ToKeeper::TakeOver { client } => self.take_over(peer, &out, client, now),
            ToKeeper::TakeTerminals { from } => self.take_terminals(peer, &out, from),
            ToKeeper::ListServers => self.list_servers(&out),
            // Retired: no build sends it any more, and an older one's is ignored.
            ToKeeper::End { .. } => tracing::debug!("End is retired; ignored"),
            ToKeeper::TakeOverResult { ok, text } => self.take_over_result(peer, ok, text),
            // The reader lets no second hello through.
            ToKeeper::Hello { .. } => {}
        }
        Flow::Go
    }

    /// Holds `terminal` (program `pid`) for server `peer`, with the master and pidfd it sent.
    fn register(
        &mut self,
        conn: u64,
        peer: u32,
        terminal: TerminalId,
        pid: u32,
        fds: Vec<OwnedFd>,
    ) {
        let Ok([master, pidfd]) = <[OwnedFd; 2]>::try_from(fds) else {
            // The reader checked the count.
            tracing::error!(conn, "a register without its two descriptors");
            return;
        };
        let held = H::from_fds(master, pidfd);
        if self.table.register(peer, terminal, pid, held).is_ok() {
            tracing::debug!(
                server = peer,
                terminal = terminal.0,
                pid,
                "holding a terminal"
            );
        } else {
            // The copies it sent drop here; the copy held stays, so a live program is never hung up.
            tracing::warn!(
                server = peer,
                terminal = terminal.0,
                pid,
                "refused a register of a terminal held already"
            );
        }
    }

    /// Starts a server for starter `conn`, with the starter's environment `env`, and answers it.
    fn start_server(
        &mut self,
        conn: u64,
        exe: Vec<u8>,
        args: Vec<Vec<u8>>,
        env: Vec<(Vec<u8>, Vec<u8>)>,
        log: Vec<u8>,
    ) -> Flow {
        let exe = PathBuf::from(OsString::from_vec(exe));
        let args: Vec<OsString> = args.into_iter().map(OsString::from_vec).collect();
        let env: Vec<(OsString, OsString)> = env
            .into_iter()
            .map(|(k, v)| (OsString::from_vec(k), OsString::from_vec(v)))
            .collect();
        let log = PathBuf::from(OsString::from_vec(log));
        match self.procs.spawn(&exe, &args, &env, &log) {
            Ok(pid) => {
                tracing::info!(pid, exe = %exe.display(), "started a server");
                self.table.server_started(pid, exe, args, env, log);
                self.starters.insert(pid, conn);
                self.send(conn, FromKeeper::Started { pid });
                Flow::Go
            }
            Err(e) => {
                let text = format!("start {}: {e}", exe.display());
                tracing::warn!(%text, "a server did not start");
                self.send(conn, FromKeeper::StartFailed { text });
                self.exit_if_empty()
            }
        }
    }

    /// Whether the keeper has nothing left: nothing held and no server.
    fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    fn exit_if_empty(&self) -> Flow {
        if self.is_empty() {
            Flow::Exit
        } else {
            Flow::Go
        }
    }
}

/// Sends server `server` (on `out`) copies of each terminal it was given, as `Orphan` items, and no end of the list
/// (`OrphansDone`): the caller decides that. The terminals whose copies could not be made (logged), which the list
/// misses; empty when it is whole.
fn send_copies<H: Hold>(
    out: &Outbox,
    server: u32,
    taken: Vec<(TerminalId, u32, &H)>,
) -> Vec<TerminalId> {
    let mut failed = Vec::new();
    for (terminal, pid, held) in taken {
        match held.copies() {
            Ok(fds) => {
                tracing::debug!(server, terminal = terminal.0, pid, "handed over a terminal");
                out.send(Out {
                    msg: FromKeeper::Orphan { terminal, pid },
                    fds: fds.into(),
                });
            }
            Err(e) => {
                tracing::error!(terminal = terminal.0, error = %e, "a terminal's descriptors cannot be copied");
                failed.push(terminal);
            }
        }
    }
    failed
}

#[cfg(test)]
mod tests;
