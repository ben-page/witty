//! The keeper's main thread: it owns the [`Table`] and the connections, and makes every decision. Its seams keep
//! it free of OS calls, so it is unit-tested: each connection's [`Link`] (an outbox), [`Processes`] (starting,
//! killing and reaping servers), [`Hold`] (what is held for a terminal), an upgrade's socketpair (`pair`), and the
//! clock, given to each handler as `now`.
//!
//! The file stays whole: an upgrade (`upgrade`), a process's exit (`exits`) and the terminals' messages (`terminals`)
//! are their own modules, and what is left is the seams' traits, the main loop and the dispatch of each message,
//! which every handler shares.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, never, select};
use witty_platform::{ChildExit, SeqStream, seq_pair};
use witty_protocol::keeper::{Environment, FromKeeper, Role, ToKeeper};

use crate::conn::{Event, HELLO_WAIT, Link, Out};
use crate::os::read_env;
use crate::{ServerId, Table};

mod exits;
mod terminals;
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
    /// Its process.
    pid: u32,
    /// The server its process was when it was accepted.
    server: Option<ServerId>,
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

    /// True if the writer accepted this packet. A stopped writer or a message from a
    /// later protocol drops the packet and its descriptors.
    fn send(&self, out: Out) -> bool {
        if !self.speaks(&out.msg) {
            tracing::debug!(
                proto = self.proto,
                since = out.msg.since(),
                "not sent: the peer's version does not have it"
            );
            return false;
        }
        self.out.send(out).is_ok()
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
    /// The latest server connection of each running server.
    server_conns: HashMap<ServerId, u64>,
    /// The starter connection that asked for each running server.
    starters: HashMap<ServerId, u64>,
    /// Every connection accepted that has not ended, welcomed or not, and the server its process was then (`None`:
    /// no server). Found once, at `Accepted`: later, its pid may name another server.
    open: HashMap<u64, Option<ServerId>>,
    /// The servers that have had a connection accepted (while they run, or until their exit is decided).
    connected: HashSet<ServerId>,
    /// The servers reaped whose exit is not decided yet, waiting for their connections' last messages
    /// (see `exits`).
    reaped: HashMap<ServerId, exits::Reaped>,
    /// Number of servers reaped so far. Reaps and takes can have identical timestamps.
    reap_count: u64,
    /// Requests in arrival order, at most one pending for each connection.
    takes: VecDeque<exits::Take>,
    /// The starter connection waiting for the upgrade in progress to end (`TakeOverDone`).
    takeover_starter: Option<u64>,
    /// When the upgrade in progress fails if it has not ended: its `TakeOver` plus [`TAKEOVER_BOUND`].
    takeover_deadline: Option<Instant>,
    /// Makes an upgrade's channel: [`seq_pair`], unless a test sets another.
    pair: fn() -> io::Result<(SeqStream, SeqStream)>,
    /// Reads a `StartServerEnv`'s environment from its file: [`read_env`], unless a test sets another.
    read_env: fn(OwnedFd) -> io::Result<Environment>,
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
            reap_count: 0,
            takes: VecDeque::new(),
            takeover_starter: None,
            takeover_deadline: None,
            pair: seq_pair,
            read_env,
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
                let server = self.table.server_named(pid);
                self.open.insert(conn, server);
                self.connected.extend(server);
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
                let server = self.open.get(&conn).copied().flatten();
                let server = server.filter(|&id| self.table.runs(id));
                let accepted = role == Role::Starter || server.is_some();
                if accepted {
                    let Link { out, flushed } = link;
                    let out = Outbox { out, proto };
                    out.send(Out::plain(FromKeeper::Welcome { proto }));
                    if let (Role::Server, Some(server)) = (role, server) {
                        self.server_conns.insert(server, conn);
                    }
                    let c = Conn {
                        role,
                        pid,
                        server,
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
                self.takes.retain(|take| take.conn != conn);
                let Some(c) = self.conns.remove(&conn) else {
                    // Never welcomed: only a reaped server's last connection may have been waited for.
                    return self.decide_due(now);
                };
                tracing::info!(conn, pid = c.pid, role = ?c.role, "disconnected");
                self.server_conns
                    .retain(|_, &mut server_conn| server_conn != conn);
                self.starters.retain(|_, &mut starter| starter != conn);
                // A connection's end never ends the keeper by itself: one accepted but not yet welcomed (or still
                // in the listen queue) would find it gone. The idle grace, counted from this event, ends a keeper
                // with nothing left; only a server exit this end lets be decided may end it now.
                self.decide_due(now)
            }
        }
    }

    fn on_msg(&mut self, conn: u64, msg: ToKeeper, fds: Vec<OwnedFd>, now: Instant) -> Flow {
        // The request can win select! against a ready SIGCHLD. Collect exits without
        // waiting before looking up the requester, which may itself have died.
        if matches!(msg, ToKeeper::TakeOrphans) && self.reap(now) == Flow::Exit {
            return Flow::Exit;
        }
        let Some(c) = self.conns.get(&conn) else {
            return Flow::Go;
        };
        let pid = c.pid;
        let out = c.out.clone();
        let server = c.server.filter(|&id| self.table.runs(id));
        match (msg, server) {
            (
                ToKeeper::StartServer {
                    exe,
                    args,
                    env,
                    log,
                },
                _,
            ) => return self.start_server(conn, exe, args, env, log),
            (ToKeeper::StartServerEnv { exe, args, log }, _) => {
                return self.start_server_env(conn, exe, args, log, fds);
            }
            (ToKeeper::List, _) => self.list(&out),
            (ToKeeper::ListServers, _) => self.list_servers(&out),
            // The reader lets no second hello through.
            (ToKeeper::Hello { .. }, _) => {}
            // Only a server sends the rest. A reaped server's exit is decided only once its connections have ended, so
            // every message it sent before dying is applied first. This one came after that decision's wait ran out:
            // what it carries (its descriptors) is dropped.
            (msg, None) => tracing::warn!(
                conn,
                pid,
                msg = msg.name(),
                "from a server whose exit was decided; ignored"
            ),
            (ToKeeper::Register { terminal, pid }, Some(server)) => {
                self.register(conn, server, terminal, pid, fds);
            }
            (ToKeeper::Close { terminal }, Some(server)) => self.close(server, &out, terminal),
            (ToKeeper::TakeOrphans, Some(server)) => self.request_orphans(server, conn, &out),
            (
                ToKeeper::ServerInfo {
                    takeover_proto,
                    build,
                },
                Some(server),
            ) => self.server_info(server, takeover_proto, build),
            (ToKeeper::TakeOver { client }, Some(server)) => {
                self.take_over(server, &out, client, now);
            }
            (ToKeeper::TakeTerminals { from }, Some(server)) => {
                self.take_terminals(server, &out, from);
            }
            // Retired: no build sends it any more, and an older one's is ignored.
            (ToKeeper::End { .. }, Some(_)) => tracing::debug!("End is retired; ignored"),
            (ToKeeper::TakeOverResult { ok, text }, Some(server)) => {
                self.take_over_result(server, ok, text);
            }
        }
        Flow::Go
    }

    /// Starts a server for starter `conn`, with its environment read from the file `fds` holds. An environment
    /// that cannot be read is a failed start.
    fn start_server_env(
        &mut self,
        conn: u64,
        exe: Vec<u8>,
        args: Vec<Vec<u8>>,
        log: Vec<u8>,
        fds: Vec<OwnedFd>,
    ) -> Flow {
        let read = <[OwnedFd; 1]>::try_from(fds)
            .map_err(|_| io::Error::other("no file"))
            .and_then(|[file]| (self.read_env)(file));
        match read {
            Ok(env) => self.start_server(conn, exe, args, env, log),
            Err(e) => {
                let text = format!("read the server's environment: {e}");
                tracing::warn!(%text, "a server did not start");
                self.send(conn, FromKeeper::StartFailed { text });
                self.exit_if_empty()
            }
        }
    }

    /// Starts a server for starter `conn`, with the starter's environment `env`, and answers it.
    fn start_server(
        &mut self,
        conn: u64,
        exe: Vec<u8>,
        args: Vec<Vec<u8>>,
        env: Environment,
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
                let server = self.table.server_started(pid, exe, args, env, log);
                self.starters.insert(server, conn);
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

#[cfg(test)]
mod tests;
