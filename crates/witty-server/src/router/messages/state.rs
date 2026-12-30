//! What the router keeps for messages between agents: the mailbox, the agents that run now, the open questions and the
//! waiters. No router access here; the glue is in the parent.

use std::collections::HashMap;
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, TryRecvError};
use witty_agents::{ConnectionId, ControlCall, ControlReply, ControlSink, ReplySender};
use witty_core::messaging::{
    AgentProcess, Answer, Mailbox, Party, PartyId, QuestionId, SavedMailbox, SeenAgent,
};
use witty_core::{AdapterId, AgentSessionId, CallerId, MESSAGE_NOTICE, TerminalId, UnixMillis};

use super::replies::Refusal;
use crate::router::RouterMsg;

/// The control socket's [`ControlSink`] into the server: a sender into the router's inbox, from
/// [`RouterInbox::control_sink`](crate::RouterInbox::control_sink). It never blocks (the inbox is unbounded). A call
/// made after the server has stopped is dropped, and its peer is told so.
#[derive(Clone)]
pub struct ControlEvents(Sender<RouterMsg>);

impl ControlEvents {
    /// A sink sending into the inbox `tx` belongs to.
    pub(crate) fn new(tx: Sender<RouterMsg>) -> Self {
        Self(tx)
    }
}

impl ControlSink for ControlEvents {
    fn call(&self, c: ControlCall) {
        let _ = self.0.send(RouterMsg::Control(c));
    }

    fn undelivered(&self, connection: ConnectionId) {
        let _ = self.0.send(RouterMsg::ControlUndelivered(connection));
    }
}

/// How agents of one kind exchange messages, as the agent host said.
#[derive(Clone, Copy)]
pub(super) struct Kind {
    pub(super) on: bool,
    pub(super) caller: CallerId,
    /// A waiter of the agent's own takes its notices.
    pub(super) waits: bool,
}

/// An agent in a terminal, as the agent host last described it.
pub(super) struct Agent {
    pub(super) adapter: AdapterId,
    pub(super) name: String,
    /// False while it is stopped behind the shell: its process still runs.
    pub(super) detected: bool,
    pub(super) process: Option<AgentProcess>,
    /// Its session; never one heard of before its process was.
    pub(super) session: Option<AgentSessionId>,
    /// Its process ended, though the terminal's launch still names the agent. True until another starts.
    pub(super) exited: bool,
    /// What the mailbox was last told of it.
    seen: Option<SeenAgent>,
}

/// A question on the screen of the agent that sent the held message.
pub(super) struct OpenQuestion {
    pub(super) id: QuestionId,
    pub(super) terminal: TerminalId,
    process: Option<AgentProcess>,
    pub(super) asked: Instant,
    reply: ReplySender,
    /// Disconnects when its connection ends.
    gone: Receiver<()>,
}

impl OpenQuestion {
    pub(super) fn new(
        id: QuestionId,
        asker: (TerminalId, Option<AgentProcess>),
        at: Instant,
        reply: ReplySender,
        gone: Receiver<()>,
    ) -> Self {
        let (terminal, process) = asker;
        Self {
            id,
            terminal,
            process,
            asked: at,
            reply,
            gone,
        }
    }
}

/// A connection that waits for an agent's next notice.
struct Waiter {
    connection: ConnectionId,
    terminal: TerminalId,
    process: AgentProcess,
    reply: ReplySender,
    gone: Receiver<()>,
}

/// Whether the connection that `gone` belongs to has ended.
pub(super) fn is_gone(gone: &Receiver<()>) -> bool {
    gone.try_recv() == Err(TryRecvError::Disconnected)
}

/// The router's side of messages between agents.
pub(in crate::router) struct Messages {
    pub(super) mailbox: Mailbox,
    pub(super) kinds: HashMap<AdapterId, Kind>,
    agents: HashMap<TerminalId, Agent>,
    questions: HashMap<ConnectionId, OpenQuestion>,
    /// At most one for each process. One of a process that is not (yet) the agent seen in its terminal is told nothing.
    waiters: Vec<Waiter>,
    /// The waiter that took the last notice in each terminal, in case the notice never reaches it.
    noticed: HashMap<TerminalId, (ConnectionId, AgentProcess)>,
    /// The processes whose last notice was lost while the agent was not seen: the mailbox is told once it is.
    lost: HashMap<TerminalId, AgentProcess>,
    /// Something changed that a notice may be due for.
    stale: bool,
    /// When a notice that is held for the user's keys is due.
    wake_at: Option<Instant>,
    /// Something changed since the last save.
    unsaved: bool,
    phase: Phase,
}

/// What of its work the mailbox does now.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The terminals this server takes over are not known yet, so no agent is taken for one that was saved.
    Held,
    Serving,
    /// Nothing more is saved: the terminals end only for a restart, or the state can no longer be trusted.
    Frozen,
}

impl Messages {
    pub(in crate::router) fn new(saved: SavedMailbox, pause_after: u8) -> Self {
        Self {
            mailbox: Mailbox::restore(saved, pause_after),
            kinds: HashMap::new(),
            agents: HashMap::new(),
            questions: HashMap::new(),
            waiters: Vec::new(),
            noticed: HashMap::new(),
            lost: HashMap::new(),
            stale: false,
            wake_at: None,
            unsaved: false,
            phase: Phase::Serving,
        }
    }

    /// Changes the limit of every pair ([`Mailbox::set_pause_after`]).
    pub(in crate::router) fn set_pause_after(&mut self, n: u8) {
        self.mailbox.set_pause_after(n);
    }

    /// Notes a change that has to be saved and that a notice may be due for.
    pub(super) fn touch(&mut self) {
        self.stale = true;
        self.unsaved = true;
    }

    /// What to save, if something changed since the last time and messages were ever used here.
    pub(in crate::router) fn take_unsaved(&mut self) -> Option<SavedMailbox> {
        let changed = !self.mailbox.take_changes().is_empty();
        self.unsaved |= changed;
        if self.phase == Phase::Frozen || !std::mem::take(&mut self.unsaved) {
            return None;
        }
        let used = self.kinds.values().any(|k| k.on)
            || !self.mailbox.messages().is_empty()
            || self.mailbox.pairs().next().is_some();
        used.then(|| self.mailbox.saved())
    }

    /// Nothing changes and nothing is saved from now on.
    pub(in crate::router) fn freeze(&mut self) {
        self.phase = Phase::Frozen;
    }

    /// The terminals taken over are told later, by [`keep_terminals`](Self::keep_terminals): no agent is followed until
    /// then.
    pub(in crate::router) fn hold(&mut self) {
        self.phase = Phase::Held;
    }

    /// The saved agents outside the terminals that still run, `live`, have exited. Called once, before any agent is
    /// followed.
    pub(super) fn keep_terminals(&mut self, live: &[TerminalId]) {
        self.mailbox.keep_terminals(|t| live.contains(&t));
        if self.phase == Phase::Held {
            self.phase = Phase::Serving;
        }
        self.touch();
    }

    /// Whether the agent in terminal `t` asks the user a question.
    pub(in crate::router) fn asks_in(&self, t: TerminalId) -> bool {
        self.questions.values().any(|q| q.terminal == t)
    }

    /// Each open question's connection: it disconnects when that ends.
    pub(in crate::router) fn question_ends(&self) -> impl Iterator<Item = &Receiver<()>> {
        self.questions.values().map(|q| &q.gone)
    }

    pub(super) fn agent(&self, t: TerminalId) -> Option<&Agent> {
        self.agents.get(&t)
    }

    /// The terminals with an agent.
    pub(super) fn terminals(&self) -> Vec<TerminalId> {
        self.agents.keys().copied().collect()
    }

    pub(super) fn kind_of(&self, p: &Party) -> Option<Kind> {
        self.kinds.get(&p.adapter).copied()
    }

    // The agents.

    /// The agent host found an agent in terminal `t`. One of the same kind whose process still runs is the same one,
    /// back from behind the shell.
    pub(super) fn detected(
        &mut self,
        t: TerminalId,
        adapter: AdapterId,
        name: String,
        now: UnixMillis,
    ) {
        let old = self
            .agents
            .get(&t)
            .and_then(|a| Some((a.adapter == adapter, a.process?)));
        let process = match old {
            Some((true, process)) => Some(process),
            Some((false, process)) => {
                self.end_process(t, process, now);
                None
            }
            None => None,
        };
        self.agents.insert(
            t,
            Agent {
                adapter,
                name,
                detected: true,
                process,
                session: None,
                exited: false,
                seen: None,
            },
        );
    }

    /// No agent is in front of terminal `t` any more. With its process known it is only stopped, until that ends.
    pub(super) fn ended(&mut self, t: TerminalId) {
        let Some(a) = self.agents.get_mut(&t) else {
            return;
        };
        a.detected = false;
        if a.process.is_none() {
            self.agents.remove(&t);
            self.mailbox.agent_left(t);
            self.touch();
        }
    }

    /// The process of terminal `t`'s agent is now `process`.
    pub(super) fn process(
        &mut self,
        t: TerminalId,
        process: Option<AgentProcess>,
        now: UnixMillis,
    ) {
        let Some(a) = self.agents.get_mut(&t).filter(|a| a.process != process) else {
            return;
        };
        let old = std::mem::replace(&mut a.process, process);
        if process.is_some() {
            a.exited = false;
        }
        let Some(old) = old else {
            return;
        };
        // What was heard before is the old process's. A session heard after its end is the next one's.
        a.session = None;
        if process.is_none() {
            a.exited = true;
            if !a.detected {
                self.agents.remove(&t);
            }
        }
        self.end_process(t, old, now);
        if process.is_none() {
            self.mailbox.agent_left(t);
        }
        self.touch();
    }

    /// Lets go of what the connections of terminal `t`'s agent process `old` wait for.
    fn end_process(&mut self, t: TerminalId, old: AgentProcess, now: UnixMillis) {
        self.withdraw(now, Some(&Refusal::exited()), |q| {
            q.terminal == t && q.process.is_none_or(|p| p == old)
        });
        self.dismiss(&Refusal::exited(), |w| w.terminal == t && w.process == old);
    }

    pub(super) fn session(&mut self, t: TerminalId, session: Option<AgentSessionId>) {
        if let Some(a) = self.agents.get_mut(&t) {
            a.exited &= session.is_none();
            a.session = session;
        }
    }

    /// Whether the mailbox is told of the agent in terminal `t`: it is in front, and its kind is not turned off. A kind
    /// without messages is told of, to be listed.
    pub(super) fn follows(&self, t: TerminalId) -> bool {
        self.phase != Phase::Held
            && self.agents.get(&t).is_some_and(|a| {
                a.detected && !a.exited && self.kinds.get(&a.adapter).is_none_or(|k| k.on)
            })
    }

    /// The agent in terminal `t` has these names now: the mailbox is told if anything about it changed.
    pub(super) fn see(
        &mut self,
        t: TerminalId,
        name: String,
        tab_name: Option<String>,
        now: UnixMillis,
    ) {
        let Some(a) = self.agents.get_mut(&t) else {
            return;
        };
        let seen = SeenAgent {
            adapter: a.adapter.clone(),
            agent_name: a.name.clone(),
            name,
            tab_name,
            session: a.session.clone(),
            process: a.process,
            terminal: t,
        };
        if a.seen.as_ref() == Some(&seen) && self.mailbox.party_at(t).is_some() {
            return;
        }
        a.seen = Some(seen.clone());
        let process = a.process;
        let p = self.mailbox.agent_seen(seen, now);
        self.touch();
        let Some(process) = process else {
            return;
        };
        if self.lost.remove(&t) == Some(process) {
            self.mailbox.notice_lost(p);
        }
        // They waited for an agent that turned out to be another process.
        self.dismiss(&Refusal::not_the_agent(), |w| {
            w.terminal == t && w.process != process
        });
    }

    /// Terminal `t` closed.
    pub(in crate::router) fn terminal_closed(&mut self, t: TerminalId, now: UnixMillis) {
        self.agents.remove(&t);
        self.noticed.remove(&t);
        self.lost.remove(&t);
        self.withdraw(now, Some(&Refusal::exited()), |q| q.terminal == t);
        self.dismiss(&Refusal::exited(), |w| w.terminal == t);
        // Before a restart nothing is told: the same sessions come back after it.
        if self.phase != Phase::Frozen {
            self.mailbox.terminal_closed(t, now);
            self.touch();
        }
    }

    /// Messages between agents of kind `adapter` work as `kind` says from now on. While they are off, its agents are not
    /// in the mailbox, as if they had exited: what waits for them stays.
    pub(super) fn set_kind(&mut self, adapter: AdapterId, kind: Kind, now: UnixMillis) {
        if !kind.on {
            let terminals: Vec<TerminalId> = self
                .agents
                .iter()
                .filter(|(_, a)| a.adapter == adapter)
                .map(|(t, _)| *t)
                .collect();
            let off = Refusal::kind_off();
            self.withdraw(now, Some(&off), |q| terminals.contains(&q.terminal));
            self.dismiss(&off, |w| terminals.contains(&w.terminal));
            for t in terminals {
                self.mailbox.agent_left(t);
            }
        }
        self.kinds.insert(adapter, kind);
        self.touch();
    }

    // The questions.

    pub(super) fn open_question(&mut self, connection: ConnectionId, q: OpenQuestion) {
        self.questions.insert(connection, q);
    }

    pub(super) fn take_question(&mut self, connection: ConnectionId) -> Option<OpenQuestion> {
        self.questions.remove(&connection)
    }

    /// Ends the questions `which` picks unanswered, telling each one's connection `why` unless that has ended.
    fn withdraw(
        &mut self,
        now: UnixMillis,
        why: Option<&Refusal>,
        which: impl Fn(&OpenQuestion) -> bool,
    ) {
        let ended: Vec<OpenQuestion> = self
            .questions
            .extract_if(|_, q| which(q))
            .map(|(_, q)| q)
            .collect();
        for q in ended {
            // Its message may have failed before, which is no error here: nothing is to be sent.
            let _ = self.mailbox.answer(q.id, Answer::Withdrawn, now);
            if let Some(why) = why {
                let _ = q.reply.send(why.reply());
            }
            self.touch();
        }
    }

    /// Ends the questions whose connection has ended.
    pub(in crate::router) fn withdraw_gone(&mut self, now: UnixMillis) {
        if !self.questions.is_empty() {
            self.withdraw(now, None, |q| is_gone(&q.gone));
        }
    }

    // The waiters and their notices.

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
        self.waiters.retain(|w| !is_gone(&w.gone));
        for old in self
            .waiters
            .extract_if(.., |w| w.terminal == t && w.process == process)
        {
            let _ = old.reply.send(ControlReply::Replaced);
        }
        let (connection, reply, gone) = call;
        self.waiters.push(Waiter {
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

    /// Ends the waiters `which` picks, telling each `why`.
    fn dismiss(&mut self, why: &Refusal, which: impl Fn(&Waiter) -> bool) {
        for w in self.waiters.extract_if(.., |w| which(w)) {
            let _ = w.reply.send(why.reply());
        }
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
                self.lost.insert(t, process);
            }
        }
    }

    /// The last reply on `connection` was not written.
    pub(super) fn undelivered(&mut self, connection: ConnectionId) {
        let notice = self
            .noticed
            .iter()
            .find(|(_, (c, _))| *c == connection)
            .map(|(t, (_, process))| (*t, *process));
        if let Some((t, process)) = notice {
            self.noticed.remove(&t);
            self.notice_lost(t, process);
        }
    }

    /// The connection the last notice for terminal `t` went to.
    #[cfg(test)]
    pub(super) fn last_noticed(&self, t: TerminalId) -> Option<ConnectionId> {
        self.noticed.get(&t).map(|(c, _)| *c)
    }

    #[cfg(test)]
    pub(super) fn has_waiter(&self, t: TerminalId) -> bool {
        self.waiters.iter().any(|w| w.terminal == t)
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
            .due_notices(now.1, reachable(&self.kinds, &self.waiters));
        for p in due {
            self.unsaved = true;
            self.give_notice(p, &wake);
        }
        self.wake_at = self
            .mailbox
            .next_due(reachable(&self.kinds, &self.waiters))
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
                wake(t, session);
            }
            return;
        }
        let Some(i) = self.waiters.iter().position(|w| w.is_for(party)) else {
            return;
        };
        // It exits with its notice, so nothing more is sent to it.
        let w = self.waiters.swap_remove(i);
        let notice = ControlReply::Notice {
            text: MESSAGE_NOTICE.to_owned(),
        };
        if w.reply.send(notice).is_ok() {
            self.noticed.insert(t, (w.connection, w.process));
        } else {
            self.mailbox.notice_lost(p);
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
