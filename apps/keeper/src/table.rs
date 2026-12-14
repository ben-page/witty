//! The keeper's table: the servers it started and the terminals it holds, what to do when a process ends, and the
//! upgrade in progress (one at most). Pure: no descriptors and no OS calls. `H` is whatever the keeper holds for a
//! terminal (in the process, its PTY master copy and the program's process handle); dropping an `H` the table gives
//! back releases it.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use jetty_protocol::TerminalId;
use jetty_protocol::keeper::HeldTerminal;

/// Most restarts of a crashed server within [`RESTART_WINDOW`]. Mirrors `jetty-server`'s `RespawnBudget` for the
/// tray helper (`HELPER_RESPAWNS` launches in `Intervals::helper_window`), which the keeper may not depend on.
pub const MAX_RESTARTS: usize = 3;

/// The span [`MAX_RESTARTS`] restarts are counted over (`Intervals::helper_window`'s 600 s).
pub const RESTART_WINDOW: Duration = Duration::from_secs(600);

/// What the keeper does after a server it started has exited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Start a new server at once, with the command line and environment the one that crashed was started
    /// with: it held terminals, which no other server can take now.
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
    /// Nothing is held and no server runs: the keeper exits.
    Exit,
}

/// Why [`Table::begin_takeover`] paired no server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakeoverError {
    /// Another upgrade is in progress: the asker tries again after it (one upgrade at a time).
    Busy,
    /// No other server runs that said it can hand over (`ServerInfo`, a takeover protocol above 0), or the only one
    /// is retiring.
    NoServer,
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
    /// Its place in start order: an upgrade pairs with the server started first.
    seq: u64,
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

/// The upgrade in progress: `new` takes over from `old`.
#[derive(Debug)]
struct Takeover {
    old: u32,
    /// `old`'s start sequence: once `old` has exited its pid may name a later server, which is no part of the
    /// upgrade. A sequence never repeats in a keeper's life.
    old_seq: u64,
    new: u32,
    /// The terminals moved from `old` to `new` (taken, or given at `old`'s exit): given back if it fails.
    moved: Vec<TerminalId>,
}

/// One held terminal.
#[derive(Debug)]
struct Kept<H> {
    /// The server that owns it: the one that registered it or took it over.
    server: u32,
    /// The server whose child its program is: the one that registered it. Ownership moves in an upgrade; the
    /// parent never does.
    parent: u32,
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
/// An orphan's exit is reported to the server that owns it now ([`Table::orphan_exited`]), and dropped when that
/// server has exited too (no server has taken it over yet).
///
/// An upgrade ([`Table::begin_takeover`]) pairs a new server with the server started before it; the new one takes
/// the old one's terminals ([`Table::take_terminals`]) and reports the end ([`Table::end_takeover`]). If the old
/// server exits meanwhile its terminals go to the new one; if the new one exits, the old one keeps everything. The old
/// server is known by its start sequence, not its pid alone, so a later server that reuses the pid is a stranger to
/// the upgrade.
#[derive(Debug)]
pub struct Table<H> {
    /// Running servers, by pid.
    servers: HashMap<u32, Server>,
    /// The next server's place in start order.
    next_seq: u64,
    terminals: HashMap<TerminalId, Kept<H>>,
    budget: RestartBudget,
    /// A `SIGTERM` (logout) reached the keeper: a server that exits is not restarted.
    restarts_stopped: bool,
    /// The upgrade in progress.
    takeover: Option<Takeover>,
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
        }
    }

    /// Records that the keeper started server `server` (its pid) with this command line and environment, which
    /// a restart re-runs.
    pub fn server_started(
        &mut self,
        server: u32,
        exe: PathBuf,
        args: Vec<OsString>,
        env: Vec<(OsString, OsString)>,
        log: PathBuf,
    ) {
        let start = Start {
            exe,
            args,
            env,
            log,
        };
        let seq = self.next_seq;
        self.next_seq += 1;
        self.servers.insert(
            server,
            Server {
                start,
                seq,
                info: None,
                retiring: false,
            },
        );
    }

    /// Server `server` says what it speaks (`ServerInfo`): its takeover protocol and its build. Ignored for a pid
    /// that is no running server.
    pub fn server_info(&mut self, server: u32, takeover_proto: u32, build: String) {
        if let Some(s) = self.servers.get_mut(&server) {
            s.info = Some((takeover_proto, build));
        }
    }

    /// Every running server, in start order: its pid, takeover protocol and build (0 and empty for one that has
    /// not said them).
    #[must_use]
    pub fn servers(&self) -> Vec<(u32, u32, &str)> {
        let mut servers: Vec<(&u32, &Server)> = self.servers.iter().collect();
        servers.sort_unstable_by_key(|(_, s)| s.seq);
        servers
            .into_iter()
            .map(|(&pid, s)| match &s.info {
                Some((proto, build)) => (pid, *proto, build.as_str()),
                None => (pid, 0, ""),
            })
            .collect()
    }

    /// Whether `pid` is a server the keeper started that has not been reported exited: only such a process may
    /// speak as a server.
    #[must_use]
    pub fn is_server(&self, pid: u32) -> bool {
        self.servers.contains_key(&pid)
    }

    /// Holds `terminal`, whose program is `pid` (a child of `server`), for `server`.
    ///
    /// # Errors
    /// `terminal` is held already (registered by this server or another, or an orphan): `h` is given back for the
    /// caller to drop, and the copy held stays, since dropping it could hang up a live program.
    pub fn register(&mut self, server: u32, terminal: TerminalId, pid: u32, h: H) -> Result<(), H> {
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

    /// Stops holding `terminal` for `server`, giving back what was held so the caller drops it. `None` when
    /// `server` does not own `terminal` (unknown, closed already, or another server's).
    pub fn close(&mut self, server: u32, terminal: TerminalId) -> Option<H> {
        if self.terminals.get(&terminal)?.server != server {
            return None;
        }
        self.terminals.remove(&terminal).map(|e| e.held)
    }

    /// Server `server` has exited at `now`: the programs it started are now the keeper's children. In an upgrade,
    /// the old server's terminals go to the new one (which waits for them: no restart), and the new server's exit
    /// ends the upgrade with everything left to the old one. First every orphan whose program `ended` says has
    /// exited is dropped (one the dead server reaped but never closed: no terminal for the next server, and no
    /// reason to restart one). With restarts stopped and no server left, nothing can take the terminals over:
    /// every one is let go, and the keeper exits. Otherwise the server is restarted when it left terminals that no
    /// running server owns, no other server runs and the budget has room; the keeper exits when nothing is held
    /// and no server runs.
    pub fn server_exited(
        &mut self,
        server: u32,
        now: Instant,
        ended: impl Fn(&H) -> bool,
    ) -> Decision {
        let (start, seq) = self
            .servers
            .remove(&server)
            .map(|s| (s.start, s.seq))
            .unzip();
        match &self.takeover {
            Some(t) if t.new == server => {
                self.end_takeover(false);
            }
            Some(t) if t.old == server && seq == Some(t.old_seq) => {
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
        let servers = &self.servers;
        self.terminals
            .retain(|_, e| servers.contains_key(&e.server) || !ended(&e.held));
        if self.release_if_stopped() > 0 || self.is_empty() {
            return Decision::Exit;
        }
        let orphans = self.terminals.values().any(|e| !self.is_server(e.server));
        if !orphans || !self.servers.is_empty() || self.restarts_stopped {
            return Decision::Wait;
        }
        match start {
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
        }
    }

    /// An orphan `pid` has exited and been reaped. When it is a held terminal's program, the terminal is
    /// forgotten (what was held drops) and, if a running server owns it, that server and the terminal are
    /// returned, to tell it the exit. `None` for an exit nobody is told about: a terminal no server has taken
    /// over yet (dropped), or a process the keeper holds nothing for.
    pub fn orphan_exited(&mut self, pid: u32) -> Option<(u32, TerminalId)> {
        let (&terminal, entry) = self
            .terminals
            .iter()
            .find(|(_, e)| e.orphaned && e.pid == pid)?;
        let server = entry.server;
        self.terminals.remove(&terminal);
        self.is_server(server).then_some((server, terminal))
    }

    /// Hands every orphan (a terminal whose owner has exited) to `server`, which now owns them, in terminal
    /// order: each terminal, its program and what is held, for the keeper to send copies of.
    pub fn take_orphans(&mut self, server: u32) -> Vec<(TerminalId, u32, &H)> {
        let servers = &self.servers;
        let mut taken: Vec<(TerminalId, u32, &H)> = self
            .terminals
            .iter_mut()
            .filter(|(_, e)| !servers.contains_key(&e.server))
            .map(|(&terminal, e)| {
                e.server = server;
                (terminal, e.pid, &e.held)
            })
            .collect();
        taken.sort_unstable_by_key(|(terminal, ..)| terminal.0);
        taken
    }

    /// Starts an upgrade: pairs server `new` with the server it takes over from, the running one started first
    /// that said it can hand over and is not retiring; its pid.
    ///
    /// # Errors
    /// [`TakeoverError::Busy`] while another upgrade is in progress; [`TakeoverError::NoServer`] when no server
    /// can hand over to `new`.
    pub fn begin_takeover(&mut self, new: u32) -> Result<u32, TakeoverError> {
        if self.takeover.is_some() {
            return Err(TakeoverError::Busy);
        }
        let (old, old_seq) = self
            .servers
            .iter()
            .filter(|&(&pid, s)| pid != new && !s.retiring && s.can_hand_over())
            .min_by_key(|(_, s)| s.seq)
            .map(|(&pid, s)| (pid, s.seq))
            .ok_or(TakeoverError::NoServer)?;
        self.takeover = Some(Takeover {
            old,
            old_seq,
            new,
            moved: Vec::new(),
        });
        Ok(old)
    }

    /// The upgrade in progress: the old server and the new one.
    #[must_use]
    pub fn takeover(&self) -> Option<(u32, u32)> {
        self.takeover.as_ref().map(|t| (t.old, t.new))
    }

    /// Whether the old server of the upgrade in progress still runs: its pid names a running server with its start
    /// sequence, not a later one that reused the pid.
    fn old_runs(&self) -> bool {
        self.takeover
            .as_ref()
            .is_some_and(|t| self.servers.get(&t.old).is_some_and(|s| s.seq == t.old_seq))
    }

    /// Forgets the upgrade in progress, which never began: no server retires and no terminal moves. For a pairing
    /// that could not be told to both servers.
    pub fn cancel_takeover(&mut self) {
        self.takeover = None;
    }

    /// Server `to` takes server `from`'s terminals in the upgrade in progress: each, now owned by `to`, with its
    /// program and what is held, in terminal order, for the keeper to send copies of. The ones given to `to` at
    /// `from`'s exit come too, and asked again, the same ones come again. Nothing unless `to` is the upgrade's new
    /// server and `from` its old one: no server takes a running server's terminals outside an upgrade, nor those of a
    /// later server that reused the old one's pid.
    pub fn take_terminals(&mut self, from: u32, to: u32) -> Vec<(TerminalId, u32, &H)> {
        if self.takeover() != Some((from, to)) {
            return Vec::new();
        }
        if self.old_runs() {
            self.move_terminals(from, to);
        }
        let Some(t) = &self.takeover else {
            return Vec::new();
        };
        let mut taken: Vec<(TerminalId, u32, &H)> = t
            .moved
            .iter()
            .filter_map(|id| {
                let e = self.terminals.get(id)?;
                (e.server == to).then_some((*id, e.pid, &e.held))
            })
            .collect();
        taken.sort_unstable_by_key(|(terminal, ..)| terminal.0);
        taken
    }

    /// Ends the upgrade in progress; the old and new servers, `None` when none was. It worked (`ok`): the old
    /// server retires. It failed: the new server retires and the terminals moved go back to the old one, if it
    /// still runs (else they stay with the new one, which is all that can take them). A server that reused the old
    /// one's pid is neither retired nor given anything.
    pub fn end_takeover(&mut self, ok: bool) -> Option<(u32, u32)> {
        let old_runs = self.old_runs();
        let t = self.takeover.take()?;
        let retiring = if ok {
            old_runs.then_some(t.old)
        } else {
            if old_runs {
                for id in &t.moved {
                    if let Some(e) = self.terminals.get_mut(id).filter(|e| e.server == t.new) {
                        e.server = t.old;
                    }
                }
            }
            Some(t.new)
        };
        if let Some(s) = retiring.and_then(|pid| self.servers.get_mut(&pid)) {
            s.retiring = true;
        }
        Some((t.old, t.new))
    }

    /// Moves every terminal `from` owns to `to`, noting each in the upgrade in progress.
    fn move_terminals(&mut self, from: u32, to: u32) {
        let Some(t) = &mut self.takeover else {
            return;
        };
        for (&id, e) in &mut self.terminals {
            if e.server == from {
                e.server = to;
                t.moved.push(id);
            }
        }
    }

    /// Every held terminal, its owner and its program, in terminal order.
    #[must_use]
    pub fn held(&self) -> Vec<HeldTerminal> {
        let mut held: Vec<HeldTerminal> = self
            .terminals
            .iter()
            .map(|(&terminal, e)| HeldTerminal {
                terminal,
                server: e.server,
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
    /// every one (its program gets its hangup once no other copy of its master is open). How many were let go.
    pub fn release_if_stopped(&mut self) -> usize {
        if !self.restarts_stopped || !self.servers.is_empty() {
            return 0;
        }
        let released = self.terminals.len();
        self.terminals.clear();
        released
    }

    /// Whether nothing is held and no server runs: the keeper has nothing left to do.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.terminals.is_empty() && self.servers.is_empty()
    }
}

#[cfg(test)]
mod tests;
