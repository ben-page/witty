//! The keeper's table: the servers it started and the terminals it holds, what to do when a process ends, and the
//! upgrade in progress (one at most). Pure: no descriptors and no OS calls. `H` is whatever the keeper holds for a
//! terminal (in the process, its PTY master copy and the program's process handle); dropping an `H` the table gives
//! back releases it.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use witty_protocol::TerminalId;
use witty_protocol::keeper::HeldTerminal;

mod upgrade;

use upgrade::Takeover;
pub use upgrade::{TakeoverEnd, TakeoverError};

/// Most restarts within [`RESTART_WINDOW`], of a server that crashed or handed over alike. Mirrors `witty-server`'s
/// `RespawnBudget` for the tray helper (`HELPER_RESPAWNS` launches in `Intervals::helper_window`), which the keeper
/// may not depend on.
pub const MAX_RESTARTS: usize = 3;

/// The span [`MAX_RESTARTS`] restarts are counted over (`Intervals::helper_window`'s 600 s).
pub const RESTART_WINDOW: Duration = Duration::from_secs(600);

/// Most exits [`Table::orphan_exited`] keeps for the next server (orphans that exited while no running server owned
/// them); past it the oldest is dropped first.
pub const MAX_ENDED: usize = 64;

/// A server the keeper started: its pid, and its place in start order. A pid is free once its process is reaped, so a
/// later server may get it while an earlier one's exit is undecided or its terminals are still held; the place never
/// repeats in a keeper's life, so a dead server's id never matches a running one. The ids sort in start order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ServerId {
    /// Its place in start order. First, so that the derived order is the start order.
    seq: u64,
    pid: u32,
}

impl ServerId {
    /// Its pid: what a message and the OS name it by.
    #[must_use]
    pub fn pid(self) -> u32 {
        self.pid
    }
}

/// How a server the keeper started ended.
///
/// Its exit code says it (the list is in `apps/server`'s `main.rs`): only a server that stopped, or stepped aside for
/// one already running, exits with 0, and only one that handed itself over in an upgrade with
/// [`SERVER_HANDED_OVER`](witty_protocol::keeper::SERVER_HANDED_OVER). Every other code, and a signal, is a crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerEnd {
    /// It exited with code 0: it meant to. It is never restarted, and what it still owned is let go. So is what an
    /// upgrade in progress moved from it, if that upgrade then fails ([`Table::end_takeover`]).
    Clean,
    /// It handed itself over to a newer build's server, so it did not mean to end what it still owns: the terminals an
    /// upgrade that failed afterwards gave back to it ([`Table::end_takeover`]). They are kept, and a server is started
    /// for them once no other runs, as after a crash ([`Table::server_exited`]). After an upgrade that worked it owns
    /// nothing.
    HandedOver,
    /// Any other exit. It is restarted for the terminals it left.
    Crashed,
}

/// What [`Table::server_exited`] did with a server's exit, and what the keeper does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exited {
    /// What the keeper does next.
    pub decision: Decision,
    /// For a [`ServerEnd::Clean`] exit, how many terminals the server still owned and so were let go; `None` for any
    /// other.
    pub let_go: Option<usize>,
    /// The upgrade this exit failed: its new server's, before it reported. `None` for any other exit.
    pub failed: Option<TakeoverEnd>,
}

/// What [`Table::orphan_exited`] did with an orphan's exit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrphanExit {
    /// A held terminal's program, owned by running server `server`: tell it the exit.
    Tell {
        /// The server that owns the terminal.
        server: ServerId,
        /// The terminal.
        terminal: TerminalId,
    },
    /// A held terminal's program that no running server owns: its exit is kept for the next server.
    Kept(TerminalId),
    /// No held terminal's program (a shell's background job, say): nothing to do.
    Unknown,
}

/// What [`Table::close`] did with a terminal: it stopped holding it, with what was held (dropping it releases it), or
/// noted the close for the end of the upgrade in progress.
#[derive(Debug, PartialEq, Eq)]
pub enum Closed<H> {
    /// The closing server registered it: its program is that server's child, which reaps its exit code.
    Own(H),
    /// The closing server took it over (after a crash or in an upgrade): its program is not that server's child,
    /// so the server can never reap its exit code.
    TakenOver(H),
    /// The closing server is the old one of the upgrade in progress, and the terminal moved from it to the new one: it
    /// stays held, and is let go only if the upgrade fails ([`Table::end_takeover`]).
    Noted {
        /// The closing server had taken it over, as for [`Closed::TakenOver`]: it can never reap its exit code.
        taken_over: bool,
    },
}

/// What the keeper does after a server it started has exited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Start a new server at once, with the command line and environment the one that exited was started
    /// with: it left terminals, or exits kept for the next server, which no other server can take now.
    Restart {
        /// The server executable.
        exe: PathBuf,
        /// Its arguments.
        args: Vec<OsString>,
        /// Its whole environment, its starter's.
        env: Vec<(OsString, OsString)>,
        /// The log its stdout and stderr append to.
        log: PathBuf,
    },
    /// Keep holding what is held and wait: another server runs, restarts are stopped, or the restart budget is
    /// spent (the next server started takes the terminals over).
    Wait,
    /// Nothing is held or kept and no server runs: the keeper exits.
    Exit,
}

/// How a server the keeper started is run again.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Start {
    exe: PathBuf,
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    log: PathBuf,
}

/// A running server.
#[derive(Debug)]
struct Server {
    start: Start,
    /// What it said in `ServerInfo`: its takeover protocol and build. `None` until it says it (a server that never
    /// does cannot hand over, nor can one that says protocol 0).
    info: Option<(u32, String)>,
    /// It is on its way out: the old server of an upgrade that worked, or the new one of an upgrade that failed.
    /// No later upgrade pairs with it.
    retiring: bool,
}

impl Server {
    /// Whether it said it can hand itself over: a takeover protocol above 0.
    fn can_hand_over(&self) -> bool {
        self.info.as_ref().is_some_and(|(proto, _)| *proto > 0)
    }
}

/// One held terminal.
#[derive(Debug)]
struct Kept<H> {
    /// The server that owns it: the one that registered it or took it over.
    server: ServerId,
    /// The server whose child its program is: the one that registered it. Ownership moves in an upgrade; the
    /// parent never does.
    parent: ServerId,
    /// Its program.
    pid: u32,
    /// Its program is the keeper's child: its parent server has exited, so the keeper reaps it. A program whose
    /// parent lives is that server's child and is reaped there.
    orphaned: bool,
    held: H,
}

/// At most [`MAX_RESTARTS`] restarts within [`RESTART_WINDOW`], so a server that crashes at start is not
/// restarted forever.
#[derive(Debug, Default)]
struct RestartBudget {
    taken: VecDeque<Instant>,
}

impl RestartBudget {
    /// Takes one restart at `now` if the window has room; `false` when it is full.
    fn try_take(&mut self, now: Instant) -> bool {
        while let Some(&first) = self.taken.front() {
            if now.saturating_duration_since(first) >= RESTART_WINDOW {
                self.taken.pop_front();
            } else {
                break;
            }
        }
        if self.taken.len() >= MAX_RESTARTS {
            return false;
        }
        self.taken.push_back(now);
        true
    }
}

/// The servers the keeper started that still run, and the terminals it holds, each owned by one server.
///
/// A server's terminals become orphans when it exits; [`Table::take_orphans`] hands them to the next server.
/// An orphan's exit is reported to the server that owns it now ([`Table::orphan_exited`]). When that server has
/// exited too (no server has taken it over yet), the exit is kept, the last [`MAX_ENDED`], for the next server
/// ([`Table::take_ended`]).
///
/// An upgrade ([`Table::begin_takeover`]) pairs a new server with the server started before it; the new one takes
/// the old one's terminals ([`Table::take_terminals`]) and reports the end ([`Table::end_takeover`]). If the old
/// server exits meanwhile its terminals go to the new one; if the upgrade fails (the new server exits or reports it, or
/// the keeper's bound passes), the old one, still running, keeps everything but what it closed meanwhile
/// ([`Table::close`]), which is let go. If the old one exited cleanly before the failure, nobody wants its terminals:
/// they are all let go.
///
/// Every server is known by its [`ServerId`], never its pid alone: one that reuses a dead server's pid is a stranger to
/// that server's terminals and to its upgrade.
#[derive(Debug)]
pub struct Table<H> {
    /// Running servers: started, and their exit not yet decided ([`Table::server_exited`]).
    servers: HashMap<ServerId, Server>,
    /// The next server's place in start order.
    next_seq: u64,
    terminals: HashMap<TerminalId, Kept<H>>,
    budget: RestartBudget,
    /// A `SIGTERM` (logout) reached the keeper: a server that exits is not restarted.
    restarts_stopped: bool,
    /// The upgrade in progress.
    takeover: Option<Takeover>,
    /// The exits of orphans no running server owned, oldest first: each terminal and its exit code, `None` for one
    /// whose code is unknown. At most [`MAX_ENDED`].
    ended: VecDeque<(TerminalId, Option<i32>)>,
}

impl<H> Default for Table<H> {
    fn default() -> Self {
        Self::new()
    }
}

impl<H> Table<H> {
    /// An empty table: no server, no terminal, restarts allowed.
    #[must_use]
    pub fn new() -> Self {
        Self {
            servers: HashMap::new(),
            next_seq: 0,
            terminals: HashMap::new(),
            budget: RestartBudget::default(),
            restarts_stopped: false,
            takeover: None,
            ended: VecDeque::new(),
        }
    }

    /// Records that the keeper started a server, whose pid is `pid`, with this command line and environment, which
    /// a restart re-runs; its id.
    pub fn server_started(
        &mut self,
        pid: u32,
        exe: PathBuf,
        args: Vec<OsString>,
        env: Vec<(OsString, OsString)>,
        log: PathBuf,
    ) -> ServerId {
        let start = Start {
            exe,
            args,
            env,
            log,
        };
        let id = ServerId {
            seq: self.next_seq,
            pid,
        };
        self.next_seq += 1;
        self.servers.insert(
            id,
            Server {
                start,
                info: None,
                retiring: false,
            },
        );
        id
    }

    /// Server `server` says what it speaks (`ServerInfo`): its takeover protocol and its build. Ignored for one
    /// that no longer runs.
    pub fn server_info(&mut self, server: ServerId, takeover_proto: u32, build: String) {
        if let Some(s) = self.servers.get_mut(&server) {
            s.info = Some((takeover_proto, build));
        }
    }

    /// Every running server, in start order: its pid, takeover protocol and build (0 and empty for one that has
    /// not said them).
    #[must_use]
    pub fn servers(&self) -> Vec<(u32, u32, &str)> {
        let mut servers: Vec<(&ServerId, &Server)> = self.servers.iter().collect();
        servers.sort_unstable_by_key(|&(id, _)| id);
        servers
            .into_iter()
            .map(|(id, s)| match &s.info {
                Some((proto, build)) => (id.pid, *proto, build.as_str()),
                None => (id.pid, 0, ""),
            })
            .collect()
    }

    /// The running server process `pid` is: the one started last with that pid, as any other is dead and waits for
    /// its exit to be decided. `None` when none has it: only a server the keeper started may speak as one.
    #[must_use]
    pub fn server_named(&self, pid: u32) -> Option<ServerId> {
        self.servers
            .keys()
            .filter(|id| id.pid == pid)
            .max()
            .copied()
    }

    /// Whether `server` still runs: its exit has not been decided ([`Table::server_exited`]).
    #[must_use]
    pub fn runs(&self, server: ServerId) -> bool {
        self.servers.contains_key(&server)
    }

    /// Holds `terminal`, whose program is `pid` (a child of `server`), for `server`.
    ///
    /// # Errors
    /// `terminal` is held already (registered by this server or another, or an orphan): `h` is given back for the
    /// caller to drop, and the copy held stays, since dropping it could hang up a live program.
    pub fn register(
        &mut self,
        server: ServerId,
        terminal: TerminalId,
        pid: u32,
        h: H,
    ) -> Result<(), H> {
        match self.terminals.entry(terminal) {
            Entry::Occupied(_) => Err(h),
            Entry::Vacant(slot) => {
                slot.insert(Kept {
                    server,
                    parent: server,
                    pid,
                    orphaned: false,
                    held: h,
                });
                Ok(())
            }
        }
    }

    /// Stops holding `terminal` for `server`, giving back what was held so the caller drops it, and whether
    /// `server` registered it or took it over ([`Closed`]).
    ///
    /// When `server` is the old server of the upgrade in progress and `terminal` moved from it to the new one, which
    /// owns it now, the close is only noted ([`Closed::Noted`]): the new server keeps the terminal if the upgrade
    /// works, and a failure lets go of it instead of giving it back ([`Table::end_takeover`]), since the old server
    /// never closes it again.
    ///
    /// `None` when `server` does not own `terminal` otherwise (unknown, closed already, or another server's).
    pub fn close(&mut self, server: ServerId, terminal: TerminalId) -> Option<Closed<H>> {
        let entry = self.terminals.get(&terminal)?;
        if entry.server != server {
            let t = self.takeover.as_mut().filter(|t| t.old == server)?;
            if !t.holds_moved(terminal, entry) {
                return None;
            }
            t.closed.insert(terminal);
            return Some(Closed::Noted {
                taken_over: entry.parent != server,
            });
        }
        let entry = self.terminals.remove(&terminal)?;
        Some(if entry.parent == server {
            Closed::Own(entry.held)
        } else {
            Closed::TakenOver(entry.held)
        })
    }

    /// Server `server` has exited at `now`, as `end` says: what the keeper does, and what a clean exit let go of
    /// ([`Exited`]). In order:
    /// 1. In an upgrade, the old server's terminals go to the new one (which waits for them: no restart), and a clean
    ///    exit is noted, since it decides what a failure does with them. The new server's exit fails the upgrade
    ///    ([`Table::end_takeover`]): everything is left to the old one, but what it had closed, which is let go, as
    ///    all of it is if that one had exited cleanly.
    /// 2. The programs it started are now the keeper's children.
    /// 3. A [`ServerEnd::Clean`] exit lets go of every terminal the server still owns: it meant to exit, and no
    ///    server will ask for them.
    /// 4. Every orphan whose program `ended` says has exited is dropped (one the dead server reaped but never
    ///    closed), and its end kept for the next server with no code.
    /// 5. With restarts stopped and no server left, nothing can take the terminals over: every one is let go, the
    ///    kept exits too, and the keeper exits.
    /// 6. A clean exit is never restarted. A server that crashed or handed over is restarted when there are terminals
    ///    that no running server owns or exits kept for the next server, no other server runs and the budget has room.
    ///    The keeper exits when nothing is held or kept and no server runs.
    pub fn server_exited(
        &mut self,
        server: ServerId,
        now: Instant,
        ended: impl Fn(&H) -> bool,
        end: ServerEnd,
    ) -> Exited {
        let start = self.servers.remove(&server).map(|s| s.start);
        let mut failed = None;
        match &mut self.takeover {
            Some(t) if t.new == server => failed = self.end_takeover(false),
            Some(t) if t.old == server => {
                t.old_stopped = end == ServerEnd::Clean;
                let new = t.new;
                self.move_terminals(server, new);
            }
            _ => {}
        }
        for entry in self.terminals.values_mut() {
            if entry.parent == server {
                entry.orphaned = true;
            }
        }
        let let_go = (end == ServerEnd::Clean).then(|| {
            let before = self.terminals.len();
            self.terminals.retain(|_, e| e.server != server);
            before - self.terminals.len()
        });
        let servers = &self.servers;
        let mut dropped = Vec::new();
        self.terminals.retain(|&terminal, e| {
            let keep = servers.contains_key(&e.server) || !ended(&e.held);
            if !keep {
                dropped.push(terminal);
            }
            keep
        });
        dropped.sort_unstable_by_key(|terminal| terminal.0);
        for terminal in dropped {
            self.keep_ended(terminal, None);
        }
        let exited = |decision| Exited {
            decision,
            let_go,
            failed,
        };
        if self.release_if_stopped() > 0 || self.is_empty() {
            return exited(Decision::Exit);
        }
        if let_go.is_some() {
            return exited(Decision::Wait);
        }
        let orphans = self.terminals.values().any(|e| !self.runs(e.server));
        let left = orphans || !self.ended.is_empty();
        if !left || !self.servers.is_empty() || self.restarts_stopped {
            return exited(Decision::Wait);
        }
        exited(match start {
            Some(Start {
                exe,
                args,
                env,
                log,
            }) if self.budget.try_take(now) => Decision::Restart {
                exe,
                args,
                env,
                log,
            },
            _ => Decision::Wait,
        })
    }

    /// An orphan `pid` has exited and been reaped, with exit code `code` (`None`: a signal ended it). When it is a
    /// held terminal's program, the terminal is forgotten (what was held drops) and, if a running server owns it,
    /// that server and the terminal are returned, to tell it the exit. A terminal no running server owns (none has
    /// taken it over yet) has its exit kept for the next server instead ([`Table::take_ended`]).
    pub fn orphan_exited(&mut self, pid: u32, code: Option<i32>) -> OrphanExit {
        let Some((&terminal, entry)) = self
            .terminals
            .iter()
            .find(|(_, e)| e.orphaned && e.pid == pid)
        else {
            return OrphanExit::Unknown;
        };
        let server = entry.server;
        self.terminals.remove(&terminal);
        if self.runs(server) {
            OrphanExit::Tell { server, terminal }
        } else {
            self.keep_ended(terminal, code);
            OrphanExit::Kept(terminal)
        }
    }

    /// Keeps `terminal`'s exit for the next server, dropping the oldest past [`MAX_ENDED`].
    fn keep_ended(&mut self, terminal: TerminalId, code: Option<i32>) {
        self.ended.push_back((terminal, code));
        while self.ended.len() > MAX_ENDED {
            self.ended.pop_front();
        }
    }

    /// The exits kept for the next server, oldest first, each terminal and its exit code (`None` when unknown);
    /// they are no longer kept. The server taking the orphans is told them.
    pub fn take_ended(&mut self) -> Vec<(TerminalId, Option<i32>)> {
        self.ended.drain(..).collect()
    }

    /// Hands every orphan (a terminal whose owner has exited) to `server`, which now owns them, in terminal
    /// order: each terminal, its program and what is held, for the keeper to send copies of.
    pub fn take_orphans(&mut self, server: ServerId) -> Vec<(TerminalId, u32, &H)> {
        let mut taken = Vec::new();
        self.offer_orphans(server, |terminal, pid, held| {
            taken.push((terminal, pid, held));
            true
        });
        taken
    }

    /// Transfer only programs whose descriptors the writer accepted. The rest remain
    /// available to the next requester if the connection failed before its Gone event.
    pub(crate) fn offer_orphans<'a>(
        &'a mut self,
        server: ServerId,
        mut accept: impl FnMut(TerminalId, u32, &'a H) -> bool,
    ) {
        let mut orphans: Vec<_> = self
            .terminals
            .iter_mut()
            .filter(|(_, entry)| !self.servers.contains_key(&entry.server))
            .collect();
        orphans.sort_unstable_by_key(|(terminal, _)| terminal.0);
        for (&terminal, entry) in orphans {
            if accept(terminal, entry.pid, &entry.held) {
                entry.server = server;
            }
        }
    }

    /// Leave any exits a stopped writer could not take for the next server.
    pub(crate) fn offer_ended(&mut self, mut accept: impl FnMut(TerminalId, Option<i32>) -> bool) {
        self.ended
            .retain(|&(terminal, code)| !accept(terminal, code));
    }

    /// Every held terminal, its owner's pid and its program, in terminal order.
    #[must_use]
    pub fn held(&self) -> Vec<HeldTerminal> {
        let mut held: Vec<HeldTerminal> = self
            .terminals
            .iter()
            .map(|(&terminal, e)| HeldTerminal {
                terminal,
                server: e.server.pid,
                pid: e.pid,
            })
            .collect();
        held.sort_unstable_by_key(|h| h.terminal.0);
        held
    }

    /// Stops restarts for good (`SIGTERM`, as at logout): a server that exits from now on is not restarted.
    pub fn stop_restarts(&mut self) {
        self.restarts_stopped = true;
    }

    /// With restarts stopped and no server running, nothing can take the terminals over any more: lets go of
    /// every one (its program gets its hangup once no other copy of its master is open), and forgets the exits kept
    /// for a next server that will not come. How many terminals were let go.
    pub fn release_if_stopped(&mut self) -> usize {
        if !self.restarts_stopped || !self.servers.is_empty() {
            return 0;
        }
        let released = self.terminals.len();
        self.terminals.clear();
        self.ended.clear();
        released
    }

    /// Whether nothing is held or kept and no server runs: the keeper has nothing left to do.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.terminals.is_empty() && self.servers.is_empty() && self.ended.is_empty()
    }
}

#[cfg(test)]
mod tests;
