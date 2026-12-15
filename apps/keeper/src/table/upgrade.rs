//! The upgrade in progress in the keeper's table (one at most): pairing a new server with the old one, moving the
//! old one's terminals, and its end, which retires one of the two (see [`Table`]).

use jetty_protocol::TerminalId;

use super::Table;

/// Why [`Table::begin_takeover`] paired no server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TakeoverError {
    /// Another upgrade is in progress: the asker tries again after it (one upgrade at a time).
    Busy,
    /// No other server runs that said it can hand over (`ServerInfo`, a takeover protocol above 0), or the only one
    /// is retiring.
    NoServer,
}

/// The upgrade in progress: `new` takes over from `old`.
#[derive(Debug)]
pub(super) struct Takeover {
    pub(super) old: u32,
    /// `old`'s start sequence: once `old` has exited its pid may name a later server, which is no part of the
    /// upgrade. A sequence never repeats in a keeper's life.
    pub(super) old_seq: u64,
    pub(super) new: u32,
    /// The terminals moved from `old` to `new` (taken, or given at `old`'s exit): given back if it fails.
    pub(super) moved: Vec<TerminalId>,
}

impl<H> Table<H> {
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
    /// still runs (else they stay with the new one, which is all that can take them); an old server given any back
    /// is marked, so its exit, even with code 0, ends as a crash ([`super::ServerEnd`]). A server that reused the
    /// old one's pid is neither retired nor given anything.
    pub fn end_takeover(&mut self, ok: bool) -> Option<(u32, u32)> {
        let old_runs = self.old_runs();
        let t = self.takeover.take()?;
        let retiring = if ok {
            old_runs.then_some(t.old)
        } else {
            if old_runs {
                let mut given_back = false;
                for id in &t.moved {
                    if let Some(e) = self.terminals.get_mut(id).filter(|e| e.server == t.new) {
                        e.server = t.old;
                        given_back = true;
                    }
                }
                // Never cleared, deliberately: a marked server that hands over again later owns nothing when it
                // exits, so taken as a crash it only leads to a `Wait`. One that later stops cleanly with terminals
                // still held is restarted rather than let go: erring to a restart keeps the programs.
                if let Some(old) = self.servers.get_mut(&t.old).filter(|_| given_back) {
                    old.given_back = true;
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
    pub(super) fn move_terminals(&mut self, from: u32, to: u32) {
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
}
