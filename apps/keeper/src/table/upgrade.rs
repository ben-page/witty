//! The upgrade in progress in the keeper's table (one at most): pairing a new server with the old one, moving the
//! old one's terminals, and its end, which retires one of the two (see [`Table`]).

use jetty_protocol::TerminalId;

use super::{ServerId, Table};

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
    pub(super) old: ServerId,
    pub(super) new: ServerId,
    /// The terminals moved from `old` to `new` (taken, or given at `old`'s exit): given back if it fails.
    pub(super) moved: Vec<TerminalId>,
}

impl<H> Table<H> {
    /// Starts an upgrade: pairs server `new` with the server it takes over from, the running one started first
    /// that said it can hand over and is not retiring; its id.
    ///
    /// # Errors
    /// [`TakeoverError::Busy`] while another upgrade is in progress; [`TakeoverError::NoServer`] when no server
    /// can hand over to `new`.
    pub fn begin_takeover(&mut self, new: ServerId) -> Result<ServerId, TakeoverError> {
        if self.takeover.is_some() {
            return Err(TakeoverError::Busy);
        }
        let old = self
            .servers
            .iter()
            .filter(|&(&id, s)| id != new && !s.retiring && s.can_hand_over())
            .map(|(&id, _)| id)
            .min_by_key(|id| id.seq)
            .ok_or(TakeoverError::NoServer)?;
        self.takeover = Some(Takeover {
            old,
            new,
            moved: Vec::new(),
        });
        Ok(old)
    }

    /// The upgrade in progress: the old server and the new one.
    #[must_use]
    pub fn takeover(&self) -> Option<(ServerId, ServerId)> {
        self.takeover.as_ref().map(|t| (t.old, t.new))
    }

    /// Forgets the upgrade in progress, which never began: no server retires and no terminal moves. For a pairing
    /// that could not be told to both servers.
    pub fn cancel_takeover(&mut self) {
        self.takeover = None;
    }

    /// Server `to` takes server `from`'s terminals in the upgrade in progress: each, now owned by `to`, with its
    /// program and what is held, in terminal order, for the keeper to send copies of. The ones given to `to` at
    /// `from`'s exit come too, and asked again, the same ones come again. Nothing unless `to` is the upgrade's new
    /// server and `from` its old one: no server takes a running server's terminals outside an upgrade.
    pub fn take_terminals(&mut self, from: ServerId, to: ServerId) -> Vec<(TerminalId, u32, &H)> {
        if self.takeover() != Some((from, to)) {
            return Vec::new();
        }
        self.move_terminals(from, to);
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
    /// still runs (else they stay with the new one, which is all that can take them). An old server that had handed
    /// over by then says so as it exits, and is restarted for them ([`super::ServerEnd::HandedOver`]).
    pub fn end_takeover(&mut self, ok: bool) -> Option<(ServerId, ServerId)> {
        let t = self.takeover.take()?;
        let retiring = if ok {
            t.old
        } else {
            if self.runs(t.old) {
                for id in &t.moved {
                    if let Some(e) = self.terminals.get_mut(id).filter(|e| e.server == t.new) {
                        e.server = t.old;
                    }
                }
            }
            t.new
        };
        if let Some(s) = self.servers.get_mut(&retiring) {
            s.retiring = true;
        }
        Some((t.old, t.new))
    }

    /// Moves every terminal `from` owns to `to`, noting each in the upgrade in progress.
    pub(super) fn move_terminals(&mut self, from: ServerId, to: ServerId) {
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
