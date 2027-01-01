//! The connections that wait for an agent's next notice, and how the notices are given.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use witty_agents::{ConnectionId, ControlReply, ReplySender};
use witty_core::messaging::{AgentProcess, Delivery, MessageId, Party, PartyId};
use witty_core::{
    AdapterId, AgentSessionId, IdGen, MESSAGE_NOTICE, TerminalId, UnixMillis, WakeId,
};

use super::replies::Refusal;
use super::state::{Agent, Kind, Messages, is_gone};

/// A connection that waits for an agent's next notice.
pub(super) struct Waiter {
    connection: ConnectionId,
    pub(super) terminal: TerminalId,
    pub(super) process: AgentProcess,
    reply: ReplySender,
    gone: Receiver<()>,
}

/// How long an idle agent can be without a waiter before that is said: the next one starts a moment after a turn's end,
/// and comes back within seconds after a restart of the server.
const WAITER_GAP: Duration = Duration::from_secs(10);

/// Whether an agent that a waiter wakes has none, though it does nothing.
#[derive(Default)]
pub(super) struct MissingWaiter {
    /// The agent says that it does nothing.
    idle: bool,
    /// Since when it has no waiter while it is idle.
    since: Option<Instant>,
    /// It has had none for [`WAITER_GAP`].
    told: bool,
}

impl MissingWaiter {
    pub(super) fn is_told(&self) -> bool {
        self.told
    }

    /// When it is to be told.
    fn due(&self) -> Option<Instant> {
        self.since.filter(|_| !self.told)?.checked_add(WAITER_GAP)
    }

    /// Whether what is told changed at `now`, the agent being without a waiter if `missing`.
    fn look(&mut self, missing: bool, now: Instant) -> bool {
        self.since = missing.then(|| self.since.unwrap_or(now));
        let told = (self.since).is_some_and(|s| now.duration_since(s) >= WAITER_GAP);
        std::mem::replace(&mut self.told, told) != told
    }
}

/// A wake asked of the agent host that has not said yet what came of it.
pub(super) struct Wake {
    id: WakeId,
    session: AgentSessionId,
    party: PartyId,
    process: Option<AgentProcess>,
    /// The messages it announces.
    messages: Vec<MessageId>,
}

impl Wake {
    /// Whether `p` is still that agent. It can have another session by now, and joining two parties changes an id, so
    /// the process says it where it is known.
    fn is(&self, p: &Party) -> bool {
        match (self.process, p.process) {
            (Some(then), Some(now)) => then == now,
            _ => self.party == p.id,
        }
    }
}

/// The turns of an agent that the host wakes, and its last notice. While what that announced is unread the agent gets no
/// other: each costs it a turn, and one reading brings everything. It is told of later messages once it has had a turn
/// for the notice and ignored it. An agent whose turns are not seen gets a notice for every message.
#[derive(Default)]
pub(super) struct Turns {
    /// It is said to be in one.
    runs: bool,
    /// A whole one was seen in the session that shows, so the end of the next will be too.
    seen: bool,
    told: Option<Told>,
}

/// The last notice of an agent that has not had a turn for it.
struct Told {
    session: AgentSessionId,
    /// A turn has started since. One that ran already is not for the notice.
    turn: bool,
}

impl Turns {
    /// The agent says whether it is idle. True if it ended a turn that can have been for its notice.
    fn idle(&mut self, idle: bool) -> bool {
        let ran = std::mem::replace(&mut self.runs, !idle);
        if !idle {
            if let Some(told) = &mut self.told {
                told.turn = true;
            }
            return false;
        }
        self.seen |= ran;
        self.told.take_if(|told| told.turn).is_some()
    }

    /// Another session shows, or none. A notice outlives a moment without one, as in a rename.
    pub(super) fn session_changed(&mut self) {
        (self.runs, self.seen) = (false, false);
    }

    /// Whether the agent, in `session`, is still to have a turn for its last notice.
    fn awaits_turn(&self, session: Option<&AgentSessionId>) -> bool {
        self.seen && (self.told.as_ref()).is_some_and(|told| Some(&told.session) == session)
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
    /// The unsettled wakes in each terminal, oldest first.
    wakes: HashMap<TerminalId, Vec<Wake>>,
    wake_ids: IdGen,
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
        self.wakes.remove(&t);
    }

    /// The agent host said what came of wake `last` for `session` in terminal `t`, and so of every earlier one for it:
    /// those that were unsettled, which they no longer are.
    pub(super) fn settle(
        &mut self,
        t: TerminalId,
        session: &AgentSessionId,
        last: WakeId,
    ) -> Vec<Wake> {
        let Some(wakes) = self.wakes.get_mut(&t) else {
            return Vec::new();
        };
        let settled = wakes.extract_if(.., |w| w.id <= last && w.session == *session);
        settled.collect()
    }

    /// Asks for a wake of `party` in terminal `t` for `messages`.
    fn add_wake(
        &mut self,
        t: TerminalId,
        party: &Party,
        session: AgentSessionId,
        messages: Vec<MessageId>,
    ) -> WakeId {
        let id = self.wake_ids.next();
        let wakes = self.wakes.entry(t).or_default();
        // The host says nothing of a wake whose agent is gone.
        wakes.retain(|w| w.is(party));
        for w in wakes.iter_mut() {
            // Announced again: it is this wake now that can fail them.
            w.messages.retain(|m| !messages.contains(m));
        }
        wakes.push(Wake {
            id,
            session,
            party: party.id,
            process: party.process,
            messages,
        });
        id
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
        if let Some(a) = self.agents.get_mut(&t)
            && a.process == Some(process)
        {
            // It can take a notice, and end, in this very turn.
            a.missing.since = None;
        }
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

    /// The wakes for terminal `t` that the agent host said nothing of yet.
    #[cfg(test)]
    pub(super) fn unsettled(&self, t: TerminalId) -> usize {
        self.waiters.wakes.get(&t).map_or(0, Vec::len)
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
        wake: impl Fn(TerminalId, AgentSessionId, WakeId),
    ) {
        if !self.stale && self.wake_at.is_none_or(|at| at > now.0) {
            return;
        }
        self.stale = false;
        let messages = self.mailbox.messages().iter();
        let waiting: Vec<(MessageId, PartyId)> = messages
            .filter(|m| m.state == Delivery::Waiting)
            .map(|m| (m.id, m.to))
            .collect();
        let held = self.held();
        let due = self.mailbox.due_notices(
            now.1,
            reachable(&self.kinds, &self.waiters.open, &self.agents, &held),
        );
        for p in due {
            self.unsaved = true;
            let announced = waiting.iter().filter(|(_, to)| *to == p);
            self.give_notice(p, announced.map(|(m, _)| *m).collect(), &wake);
        }
        let held = self.held();
        let reach = reachable(&self.kinds, &self.waiters.open, &self.agents, &held);
        self.wake_at = self.mailbox.next_due(reach).and_then(|due| {
            let wait = Duration::from_millis(due.0.saturating_sub(now.1.0));
            now.0.checked_add(wait)
        });
    }

    /// The agents that get no notice now, for they have yet to act on their last one ([`Turns`]). Forgets the notices of
    /// which nothing is unread.
    fn held(&mut self) -> HashSet<PartyId> {
        let messages = self.mailbox.messages().iter();
        let told: HashSet<PartyId> = messages
            .filter(|m| m.state == Delivery::Notified)
            .map(|m| m.to)
            .collect();
        let agents = self.agents.iter_mut();
        agents
            .filter_map(|(t, a)| {
                let p = self.mailbox.party_at(*t)?.id;
                if !told.contains(&p) {
                    a.turns.told = None;
                }
                let held = a.turns.awaits_turn(a.session.as_ref());
                held.then_some(p)
            })
            .collect()
    }

    /// Tells `p` that `messages` wait for it.
    fn give_notice(
        &mut self,
        p: PartyId,
        messages: Vec<MessageId>,
        wake: impl Fn(TerminalId, AgentSessionId, WakeId),
    ) {
        let Some(party) = self.mailbox.party(p) else {
            return;
        };
        let (Some(t), Some(kind)) = (party.terminal, self.kind_of(party)) else {
            return;
        };
        if !kind.waits {
            if let Some(session) = party.session.clone() {
                let id = self.waiters.add_wake(t, party, session.clone(), messages);
                if let Some(a) = self.agents.get_mut(&t) {
                    a.turns.told = Some(Told {
                        session: session.clone(),
                        turn: false,
                    });
                }
                wake(t, session, id);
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

    /// The agent host could not wake the session of `of` in terminal `t`, says that of its wake and of every unsettled one
    /// before: the messages those announced to the agent that runs there now fail.
    pub(super) fn wake_failed(
        &mut self,
        t: TerminalId,
        of: (&AgentSessionId, WakeId),
        why: &str,
        now: UnixMillis,
    ) {
        let failed = self.waiters.settle(t, of.0, of.1);
        let Some(p) = self.mailbox.party_at(t) else {
            return;
        };
        let announced: Vec<MessageId> = failed.into_iter().flat_map(|w| w.messages).collect();
        if !announced.is_empty() {
            self.mailbox.wake_failed(p.id, &announced, why, now);
            self.touch();
        }
    }

    /// The agent host says no more of its wakes in the terminals `which` picks: it ends with this server, or has dropped
    /// them. One it said nothing of may never reach its agent, so what is announced to that waits for a notice again. If
    /// the wake did reach it, the agent is told twice.
    pub(super) fn wakes_lost(&mut self, which: impl Fn(TerminalId) -> bool) {
        let lost: Vec<_> = self.waiters.wakes.extract_if(|t, _| which(*t)).collect();
        for (t, wakes) in lost {
            let party = self.mailbox.party_at(t);
            let party = party.filter(|p| wakes.iter().any(|w| w.is(p)));
            if let Some(p) = party.map(|p| p.id) {
                self.mailbox.notice_lost(p);
            }
        }
    }

    /// The agent in terminal `t` says whether it does nothing.
    pub(super) fn idle(&mut self, t: TerminalId, idle: bool) {
        if let Some(a) = self.agents.get_mut(&t) {
            a.missing.idle = idle;
            self.stale |= a.turns.idle(idle);
        }
    }

    /// Notes which idle agents have no waiter at `now`.
    pub(super) fn look_for_waiters(&mut self, now: Instant) {
        for (t, a) in &mut self.agents {
            let kind = self.kinds.get(&a.adapter);
            let has_waiter = |p: AgentProcess| {
                let mut open = self.waiters.open.iter();
                open.any(|w| w.terminal == *t && w.process == p && !is_gone(&w.gone))
            };
            let missing = a.missing.idle
                && a.detected
                && kind.is_some_and(|k| k.on && k.waits)
                && a.process.is_some_and(|p| !has_waiter(p));
            self.feed.stale |= a.missing.look(missing, now);
        }
    }

    /// When a notice is due next, or an agent has been without a waiter for too long.
    pub(in crate::router) fn deadline(&self) -> Option<Instant> {
        let missing = self.agents.values().filter_map(|a| a.missing.due());
        missing.chain(self.wake_at).min()
    }
}

impl Waiter {
    fn is_for(&self, p: &Party) -> bool {
        p.terminal == Some(self.terminal) && p.process == Some(self.process)
    }
}

/// Whether a notice for a party would reach it now. One that is woken through its session has to show that session: the
/// one it is only remembered by can be gone from the screen, as after `/new` in Codex. Those in `held` are not to get
/// one.
fn reachable<'a>(
    kinds: &'a HashMap<AdapterId, Kind>,
    waiters: &'a [Waiter],
    agents: &'a HashMap<TerminalId, Agent>,
    held: &'a HashSet<PartyId>,
) -> impl Fn(&Party) -> bool + 'a {
    move |p| {
        kinds.get(&p.adapter).is_some_and(|k| {
            k.on && if k.waits {
                waiters.iter().any(|w| w.is_for(p))
            } else {
                let agent = p.terminal.and_then(|t| agents.get(&t));
                let shows = p.session.is_some() && agent.is_some_and(|a| a.session == p.session);
                shows && !held.contains(&p.id)
            }
        })
    }
}
