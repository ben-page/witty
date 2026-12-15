//! The upgrade in progress in the keeper's table (one at most): pairing a new server with the old one, moving the
//! old one's terminals, and its end, which retires one of the two (see [`Table`]).

use std::collections::HashSet;

use jetty_protocol::TerminalId;

use super::{Kept, ServerId, Table};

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
    /// The terminals moved from `old` to `new` (taken, or given at `old`'s exit): given back if it fails, or let go if
    /// `old` has stopped or closed them.
    pub(super) moved: Vec<TerminalId>,
    /// Those of `moved` that `old` closed while `new` owned them: let go if it fails.
    pub(super) closed: HashSet<TerminalId>,
    /// `old` has exited cleanly. It stopped, unless it is an older build's that handed over, which also exits 0: so this
    /// ends nothing by itself, and only a failure reads it.
    pub(super) old_stopped: bool,
}

impl Takeover {
    /// Whether `held`, the terminal held as `id`, is one moved from `old` that `new` still owns. One `new` registered
    /// is not, even under the id of one moved that it has closed.
    pub(super) fn holds_moved<H>(&self, id: TerminalId, held: &Kept<H>) -> bool {
        held.server == self.new && held.parent != self.new && self.moved.contains(&id)
    }
}

/// How [`Table::end_takeover`] ended an upgrade.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TakeoverEnd {
    /// The old server.
    pub old: ServerId,
    /// The new one.
    pub new: ServerId,
    /// When it failed, how many terminals moved from the old server were let go because that server had closed them
    /// meanwhile ([`Table::close`]); 0 for one that worked.
    pub closed: usize,
    /// When it failed after its old server had exited cleanly, how many of the other terminals moved from it were let
    /// go; `None` for any other end, which lets go of none of them.
    pub let_go: Option<usize>,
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
            .min()
            .ok_or(TakeoverError::NoServer)?;
        self.takeover = Some(Takeover {
            old,
            new,
            moved: Vec::new(),
            closed: HashSet::new(),
            old_stopped: false,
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

    /// Ends the upgrade in progress; `None` when none was. It worked (`ok`): the old server retires, and the new one
    /// keeps every terminal, those the old one closed included. It failed: the new server retires, and each terminal
    /// moved that it still owns (never one it registered itself)
    /// - is let go, if the old server closed it meanwhile ([`Table::close`]), whether that server still runs or not:
    ///   its program ended, its tab was closed or that server refused it, and it never closes it again;
    /// - else is let go, if the old server exited cleanly: it stopped, and ended its programs;
    /// - else goes back to the old server, if it still runs. If that one had handed over by then, it says so as it
    ///   exits, and a server is started for them ([`super::ServerEnd::HandedOver`]);
    /// - else stays with the new server, which is all that can take it.
    pub fn end_takeover(&mut self, ok: bool) -> Option<TakeoverEnd> {
        let t = self.takeover.take()?;
        let (mut closed, mut stopped) = (0, 0);
        if !ok {
            let old_runs = self.runs(t.old);
            self.terminals.retain(|&id, e| {
                if !t.holds_moved(id, e) {
                    return true;
                }
                if t.closed.contains(&id) {
                    closed += 1;
                    return false;
                }
                if t.old_stopped {
                    stopped += 1;
                    return false;
                }
                if old_runs {
                    e.server = t.old;
                }
                true
            });
        }
        let retiring = if ok { t.old } else { t.new };
        if let Some(s) = self.servers.get_mut(&retiring) {
            s.retiring = true;
        }
        Some(TakeoverEnd {
            old: t.old,
            new: t.new,
            closed,
            let_go: (!ok && t.old_stopped).then_some(stopped),
        })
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
