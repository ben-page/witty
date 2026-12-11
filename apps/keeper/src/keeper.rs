//! The keeper's main thread: it owns the [`Table`] and the connections, and makes every decision. Its seams keep
//! it free of OS calls, so it is unit-tested: each connection's [`Link`] (an outbox), [`Processes`] (starting and
//! reaping servers), [`Hold`] (what is held for a terminal), and the clock, given to each handler as `now`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, never, select};
use jetty_platform::ChildExit;
use jetty_protocol::keeper::{FromKeeper, Role, ToKeeper};

use crate::conn::{Event, HELLO_WAIT, Link, Out};
use crate::{Decision, Table};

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
    /// Queues `out`, unless the connection's version does not have its message (it is dropped, with its
    /// descriptors), or the writer has stopped.
    fn send(&self, out: Out) {
        if out.msg.since() > self.proto {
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
        }
    }

    /// Handles events, children's exits (a wake-up on `child`) and `SIGTERM` until the keeper has nothing left.
    pub fn run(&mut self, events: Receiver<Event>, child: &Receiver<()>) {
        let mut events = events;
        let term = self.term.clone();
        loop {
            // With nothing held and no server, the keeper exits once no connection has come for the grace.
            let idle = if self.table.is_empty() {
                crossbeam_channel::at(self.last_seen + IDLE_GRACE)
            } else {
                never()
            };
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
            Event::Accepted => Flow::Go,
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
            Event::Msg { conn, msg, fds } => self.on_msg(conn, msg, fds),
            Event::Gone { conn } => {
                if let Some(c) = self.conns.remove(&conn) {
                    tracing::info!(conn, pid = c.pid, role = ?c.role, "disconnected");
                    if self.server_conns.get(&c.pid) == Some(&conn) {
                        self.server_conns.remove(&c.pid);
                    }
                    self.starters.retain(|_, &mut starter| starter != conn);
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

    fn on_msg(&mut self, conn: u64, msg: ToKeeper, fds: Vec<OwnedFd>) -> Flow {
        let Some(c) = self.conns.get(&conn) else {
            return Flow::Go;
        };
        let peer = c.pid;
        let out = c.out.clone();
        let from_server = matches!(
            msg,
            ToKeeper::Register { .. } | ToKeeper::Close { .. } | ToKeeper::TakeOrphans
        );
        if from_server && !self.table.is_server(peer) {
            // The server exited after sending it: what it held is already the next server's.
            tracing::warn!(
                conn,
                pid = peer,
                ?msg,
                "from a server that has exited; ignored"
            );
            return Flow::Go;
        }
        match msg {
            ToKeeper::StartServer {
                exe,
                args,
                env,
                log,
            } => {
                return self.start_server(conn, exe, args, env, log);
            }
            ToKeeper::Register { terminal, pid } => {
                let Ok([master, pidfd]) = <[OwnedFd; 2]>::try_from(fds) else {
                    // The reader checked the count.
                    tracing::error!(conn, "a register without its two descriptors");
                    return Flow::Go;
                };
                tracing::info!(
                    server = peer,
                    terminal = terminal.0,
                    pid,
                    "holding a terminal"
                );
                self.table
                    .register(peer, terminal, pid, H::from_fds(master, pidfd));
            }
            ToKeeper::Close { terminal } => {
                if self.table.close(peer, terminal).is_some() {
                    tracing::info!(server = peer, terminal = terminal.0, "closed a terminal");
                } else {
                    tracing::debug!(
                        server = peer,
                        terminal = terminal.0,
                        "close of a terminal not held for it"
                    );
                }
            }
            ToKeeper::TakeOrphans => {
                for (terminal, pid, held) in self.table.take_orphans(peer) {
                    match held.copies() {
                        Ok(fds) => {
                            tracing::info!(
                                server = peer,
                                terminal = terminal.0,
                                pid,
                                "handed over an orphan"
                            );
                            out.send(Out {
                                msg: FromKeeper::Orphan { terminal, pid },
                                fds: fds.into(),
                            });
                        }
                        Err(e) => {
                            tracing::error!(terminal = terminal.0, error = %e, "an orphan's descriptors cannot be copied");
                        }
                    }
                }
                out.send(Out::plain(FromKeeper::OrphansDone));
            }
            ToKeeper::List => {
                out.send(Out::plain(FromKeeper::Held {
                    terminals: self.table.held(),
                }));
            }
            // The reader lets no second hello through.
            ToKeeper::Hello { .. } => {}
        }
        Flow::Go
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

    /// Reaps every child that has exited (never waiting) and acts on each, at `now`.
    pub fn reap(&mut self, now: Instant) -> Flow {
        loop {
            match self.procs.reap() {
                Ok(Some((pid, exit))) => {
                    if self.on_exit(pid, exit, now) == Flow::Exit {
                        return Flow::Exit;
                    }
                }
                Ok(None) => return Flow::Go,
                Err(e) => {
                    tracing::error!(error = %e, "reaping failed");
                    return Flow::Go;
                }
            }
        }
    }

    fn on_exit(&mut self, pid: u32, exit: ChildExit, now: Instant) -> Flow {
        let code = match exit {
            ChildExit::Code(code) => Some(code),
            ChildExit::Signal(_) => None,
        };
        if !self.table.is_server(pid) {
            if let Some((server, terminal)) = self.table.orphan_exited(pid) {
                if let Some(&conn) = self.server_conns.get(&server) {
                    self.send(conn, FromKeeper::Exited { terminal, code });
                } else {
                    tracing::info!(
                        terminal = terminal.0,
                        ?exit,
                        "an orphan exited; its server is not connected"
                    );
                }
            } else {
                tracing::info!(pid, ?exit, "reaped an orphan no server is told about");
            }
            return self.exit_if_empty();
        }
        tracing::info!(pid, ?exit, "a server exited");
        self.server_conns.remove(&pid);
        if let Some(conn) = self.starters.remove(&pid) {
            self.send(conn, FromKeeper::ServerExited { code });
        }
        match decide_server_exit(&mut self.table, &self.term, pid, now) {
            Decision::Restart {
                exe,
                args,
                env,
                log,
            } => {
                match self.procs.spawn(&exe, &args, &env, &log) {
                    Ok(new) => {
                        tracing::warn!(
                            crashed = pid,
                            pid = new,
                            "restarted the server: it left terminals"
                        );
                        self.table.server_started(new, exe, args, env, log);
                    }
                    Err(e) => {
                        tracing::error!(error = %e, "the server did not restart; its terminals stay held");
                    }
                }
                Flow::Go
            }
            Decision::Wait => {
                tracing::info!("no restart; what is held stays held");
                Flow::Go
            }
            Decision::Exit => Flow::Exit,
        }
    }

    fn exit_if_empty(&self) -> Flow {
        if self.table.is_empty() {
            Flow::Exit
        } else {
            Flow::Go
        }
    }
}

/// Server `pid` has exited at `now`: what to do. A `SIGTERM` waiting on `term` is applied first: `select!` picks
/// among ready arms at random, so at logout the server's exit may be handled before the keeper's own `SIGTERM`, and
/// that server must not be restarted. Orphans whose program has exited are dropped first ([`Table::server_exited`]).
fn decide_server_exit<H: Hold>(
    table: &mut Table<H>,
    term: &Receiver<()>,
    pid: u32,
    now: Instant,
) -> Decision {
    if term.try_recv().is_ok() {
        tracing::info!("SIGTERM: a server that exits from now on is not restarted");
        table.stop_restarts();
    }
    table.server_exited(pid, now, H::has_exited)
}

#[cfg(test)]
mod tests;
