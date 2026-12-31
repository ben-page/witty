//! The connections that wait for an agent's next notice, and how the notices are given.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::time::Instant;

use crossbeam_channel::Receiver;
use witty_agents::{ConnectionId, ControlReply, ReplySender};
use witty_core::messaging::{AgentProcess, Party, PartyId};
use witty_core::{AdapterId, AgentSessionId, MESSAGE_NOTICE, TerminalId, UnixMillis};

use super::replies::Refusal;
use super::state::{Kind, Messages, is_gone};

/// A connection that waits for an agent's next notice.
pub(super) struct Waiter {
    connection: ConnectionId,
    pub(super) terminal: TerminalId,
    pub(super) process: AgentProcess,
    reply: ReplySender,
    gone: Receiver<()>,
}

/// Whom the agent host was asked to wake.
struct Woken {
    session: AgentSessionId,
    party: PartyId,
    process: Option<AgentProcess>,
}

impl Woken {
    /// Whether `p` is still that agent. It can have another session by now, and joining two parties changes an id, so
    /// the process says it where it is known.
    fn is(&self, p: &Party) -> bool {
        match (self.process, p.process) {
            (Some(then), Some(now)) => then == now,
            _ => self.party == p.id,
        }
    }
}

/// The waiters, and the notices that did not arrive.
#[derive(Default)]
pub(super) struct Waiters {
    /// At most one for each process. One of a process that is not (yet) the agent seen in its terminal is told nothing.
    open: Vec<Waiter>,
    /// The waiter that took the last notice in each terminal, in case the notice never reaches it.
    noticed: HashMap<TerminalId, (ConnectionId, AgentProcess)>,
    /// The processes whose last notice was lost while the agent was not seen: the mailbox is told once it is.
    lost: HashMap<TerminalId, AgentProcess>,
    /// Whom the last wake in each terminal was for, in case it fails.
    woken: HashMap<TerminalId, Woken>,
}

impl Waiters {
    /// Ends the waiters `which` picks, telling each `why`.
    pub(super) fn dismiss(&mut self, why: &Refusal, which: impl Fn(&Waiter) -> bool) {
        for w in self.open.extract_if(.., |w| which(w)) {
            let _ = w.reply.send(why.reply());
        }
    }

    /// The process whose last notice was lost while no agent was seen in terminal `t`, taken.
    pub(super) fn take_lost(&mut self, t: TerminalId) -> Option<AgentProcess> {
        self.lost.remove(&t)
    }

    /// Terminal `t` closed: no notice there is given again.
    pub(super) fn forget(&mut self, t: TerminalId) {
        self.noticed.remove(&t);
        self.lost.remove(&t);
        self.woken.remove(&t);
    }
}

impl Messages {
    /// `call`, from `process` in terminal `t`, waits for the agent's next notice. With `reconnecting` it never got the
    /// last one: a waiter that has a notice does not wait again. An older waiter of the process gives way.
    ///
    /// The agent may not have been seen yet: a waiter starts with it, or comes back before a restarted server looked.
    pub(super) fn wait(
        &mut self,
        t: TerminalId,
        process: AgentProcess,
        call: (ConnectionId, ReplySender, Receiver<()>),
        reconnecting: bool,
    ) {
        let open = &mut self.waiters.open;
        open.retain(|w| !is_gone(&w.gone));
        for old in open.extract_if(.., |w| w.terminal == t && w.process == process) {
            let _ = old.reply.send(ControlReply::Replaced);
        }
        let (connection, reply, gone) = call;
        open.push(Waiter {
            connection,
            terminal: t,
            process,
            reply,
            gone,
        });
        if reconnecting {
            self.notice_lost(t, process);
        }
        self.stale = true;
    }

    /// The last notice for `process`, the agent of terminal `t`, never reached it. If it is not seen now, that is
    /// remembered until it is.
    fn notice_lost(&mut self, t: TerminalId, process: AgentProcess) {
        match self.mailbox.party_at(t) {
            Some(p) if p.process == Some(process) => {
                let id = p.id;
                self.mailbox.notice_lost(id);
                self.touch();
            }
            _ => {
                self.waiters.lost.insert(t, process);
            }
        }
    }

    /// The last reply on `connection` was not written: if it was a notice, that is lost.
    pub(super) fn notice_undelivered(&mut self, connection: ConnectionId) {
        let notice = self
            .waiters
            .noticed
            .iter()
            .find(|(_, (c, _))| *c == connection)
            .map(|(t, (_, process))| (*t, *process));
        if let Some((t, process)) = notice {
            self.waiters.noticed.remove(&t);
            self.notice_lost(t, process);
        }
    }

    /// The connection the last notice for terminal `t` went to.
    #[cfg(test)]
    pub(super) fn last_noticed(&self, t: TerminalId) -> Option<ConnectionId> {
        self.waiters.noticed.get(&t).map(|(c, _)| *c)
    }

    #[cfg(test)]
    pub(super) fn has_waiter(&self, t: TerminalId) -> bool {
        self.waiters.open.iter().any(|w| w.terminal == t)
    }

    /// Gives every notice due at `now`: to an agent's waiter, or through `wake`. A notice waits until its agent can be
    /// reached.
    pub(super) fn give_notices(
        &mut self,
        now: (Instant, UnixMillis),
        wake: impl Fn(TerminalId, AgentSessionId),
    ) {
        if !self.stale && self.wake_at.is_none_or(|at| at > now.0) {
            return;
        }
        self.stale = false;
        let due = self
            .mailbox
            .due_notices(now.1, reachable(&self.kinds, &self.waiters.open));
        for p in due {
            self.unsaved = true;
            self.give_notice(p, &wake);
        }
        self.wake_at = self
            .mailbox
            .next_due(reachable(&self.kinds, &self.waiters.open))
            .and_then(|due| {
                let wait = std::time::Duration::from_millis(due.0.saturating_sub(now.1.0));
                now.0.checked_add(wait)
            });
    }

    fn give_notice(&mut self, p: PartyId, wake: impl Fn(TerminalId, AgentSessionId)) {
        let Some(party) = self.mailbox.party(p) else {
            return;
        };
        let (Some(t), Some(kind)) = (party.terminal, self.kind_of(party)) else {
            return;
        };
        if !kind.waits {
            if let Some(session) = party.session.clone() {
                let woken = Woken {
                    session: session.clone(),
                    party: p,
                    process: party.process,
                };
                self.waiters.woken.insert(t, woken);
                wake(t, session);
            }
            return;
        }
        let Some(i) = self.waiters.open.iter().position(|w| w.is_for(party)) else {
            return;
        };
        // It exits with its notice, so nothing more is sent to it.
        let w = self.waiters.open.swap_remove(i);
        let notice = ControlReply::Notice {
            text: MESSAGE_NOTICE.to_owned(),
        };
        if w.reply.send(notice).is_ok() {
            self.waiters.noticed.insert(t, (w.connection, w.process));
        } else {
            self.mailbox.notice_lost(p);
        }
    }

    /// The agent host could not wake `session` in terminal `t`: its messages fail, unless another agent runs there now or
    /// a later wake is on its way.
    pub(super) fn wake_failed(
        &mut self,
        t: TerminalId,
        session: &AgentSessionId,
        why: String,
        now: UnixMillis,
    ) {
        let Entry::Occupied(last) = self.waiters.woken.entry(t) else {
            return;
        };
        if last.get().session != *session {
            return;
        }
        let woken = last.remove();
        let party = self.mailbox.party_at(t).filter(|p| woken.is(p));
        if let Some(p) = party.map(|p| p.id) {
            self.mailbox.wake_failed(p, why, now);
            self.touch();
        }
    }

    /// When a notice is due next.
    pub(in crate::router) fn deadline(&self) -> Option<Instant> {
        self.wake_at
    }
}

impl Waiter {
    fn is_for(&self, p: &Party) -> bool {
        p.terminal == Some(self.terminal) && p.process == Some(self.process)
    }
}

/// Whether a notice for a party would reach it now.
fn reachable<'a>(
    kinds: &'a HashMap<AdapterId, Kind>,
    waiters: &'a [Waiter],
) -> impl Fn(&Party) -> bool + 'a {
    move |p| {
        kinds.get(&p.adapter).is_some_and(|k| {
            k.on && if k.waits {
                waiters.iter().any(|w| w.is_for(p))
            } else {
                p.session.is_some()
            }
        })
    }
}
