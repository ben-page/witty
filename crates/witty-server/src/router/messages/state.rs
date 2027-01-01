//! What the router keeps for messages between agents: the mailbox, the agents that run now, the open questions and the
//! waiters (in [`waiters`](super::waiters)). No router access here; the glue is in the parent.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, TryRecvError};
use witty_agents::{ConnectionId, ControlCall, ControlSink, ReplySender};
use witty_core::messaging::{
    AgentProcess, Answer, Mailbox, MessageId, Party, PartyId, QuestionId, SavedMailbox, SeenAgent,
    Withdrawal, clean_name,
};
use witty_core::{
    AdapterId, AgentSessionId, CallerId, MailboxStore, MessagingChange, TerminalId, UnixMillis,
};
use witty_protocol::WireName;

use super::consent::AskedKinds;
use super::feed::{Feed, MessageViews};
use super::replies::Refusal;
use super::waiters::{MissingWaiter, Turns, Waiters};
use crate::router::RouterMsg;

/// What the user is told once when the saved messages could not be read.
const MESSAGES_LOST: &str = "Witty could not read its saved messages between agents. It may have forgotten which agents you \
     stopped or turned off, so it asks you before any two agents go on.";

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
    /// What the host is doing about that.
    pub(super) change: Option<MessagingChange>,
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
    /// Nothing was said in its session yet, so that it cannot be resumed.
    unsaid: bool,
    /// Its process ended, though the terminal's launch still names the agent. True until another starts.
    pub(super) exited: bool,
    pub(super) missing: MissingWaiter,
    pub(super) turns: Turns,
    /// What the mailbox was last told of it.
    seen: Option<SeenAgent>,
}

impl Agent {
    /// The session that a new start of it can resume.
    pub(super) fn resumable(&self) -> Option<&AgentSessionId> {
        self.session.as_ref().filter(|_| !self.unsaid)
    }
}

/// A question on the screen of the agent that sent the held message.
pub(super) struct OpenQuestion {
    /// The mailbox knows which agents it is about ([`Mailbox::asked_about`]): their ids can change while it is open.
    pub(super) id: QuestionId,
    pub(super) terminal: TerminalId,
    process: Option<AgentProcess>,
    reply: ReplySender,
    /// Disconnects when its connection ends.
    gone: Receiver<()>,
}

impl OpenQuestion {
    pub(super) fn new(
        id: QuestionId,
        asker: (TerminalId, Option<AgentProcess>),
        reply: ReplySender,
        gone: Receiver<()>,
    ) -> Self {
        let (terminal, process) = asker;
        Self {
            id,
            terminal,
            process,
            reply,
            gone,
        }
    }
}

/// Messages given to a connection, which marked them read.
struct Reading {
    connection: ConnectionId,
    messages: Vec<MessageId>,
    gone: Receiver<()>,
}

/// Most readings kept whose connection has ended. The report that a reply was lost follows that end at once, so one this
/// far back arrived.
const MAX_ENDED_READINGS: usize = 64;

/// Whether the connection that `gone` belongs to has ended.
pub(super) fn is_gone(gone: &Receiver<()>) -> bool {
    gone.try_recv() == Err(TryRecvError::Disconnected)
}

/// The router's side of messages between agents.
pub(in crate::router) struct Messages {
    pub(super) mailbox: Mailbox,
    pub(super) kinds: HashMap<AdapterId, Kind>,
    /// What the user calls each kind.
    pub(super) kind_names: HashMap<AdapterId, WireName>,
    pub(super) agents: HashMap<TerminalId, Agent>,
    /// The terminals whose agent has to start again before it can use messages. The agent host tells each change, so
    /// this outlives what is known of the agent.
    pub(super) restarts: HashSet<TerminalId>,
    /// The questions whether to turn them on that windows show.
    pub(in crate::router) asked: AskedKinds,
    pub(super) questions: HashMap<ConnectionId, OpenQuestion>,
    pub(super) waiters: Waiters,
    /// The replies that carried messages, oldest first, in case one never reaches its peer.
    readings: Vec<Reading>,
    /// Something changed that a notice may be due for.
    pub(super) stale: bool,
    /// When a notice that is held for the user's keys is due.
    pub(super) wake_at: Option<Instant>,
    /// Something changed since the last save.
    pub(super) unsaved: bool,
    file: File,
    /// The name of that file, for display, if its store has one.
    file_name: Option<String>,
    /// The last save before a restart, which nothing follows. Whether it worked is logged as the server exits.
    pub(in crate::router) for_restart: Option<Receiver<bool>>,
    phase: Phase,
    /// The control socket did not open, and is tried again.
    pub(super) no_socket: bool,
    /// The limit of every pair, for a mailbox that is loaded later.
    pub(super) pause_after: u8,
    /// What each terminal's view says of messages.
    pub(in crate::router) views: MessageViews,
    pub(super) feed: Feed,
}

/// What the file of the messages has.
#[derive(Clone, Copy, PartialEq, Eq)]
enum File {
    /// Nothing: messages were never used here.
    None,
    /// Messages: they were read from there, or saved.
    Kept,
    /// Something that could not be read, and the user has not been told.
    Unread,
}

impl File {
    /// The file that `saved` was read from.
    fn with(saved: &SavedMailbox) -> Self {
        if *saved == SavedMailbox::default() {
            Self::None
        } else {
            Self::Kept
        }
    }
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
            file: File::with(&saved),
            file_name: None,
            mailbox: Mailbox::restore(saved, pause_after),
            kinds: HashMap::new(),
            kind_names: HashMap::new(),
            agents: HashMap::new(),
            restarts: HashSet::new(),
            asked: AskedKinds::default(),
            questions: HashMap::new(),
            waiters: Waiters::default(),
            readings: Vec::new(),
            stale: false,
            wake_at: None,
            unsaved: false,
            for_restart: None,
            phase: Phase::Serving,
            no_socket: false,
            pause_after,
            views: MessageViews::default(),
            feed: Feed::default(),
        }
    }

    /// The messages of a server that starts with what `store` gives, or without it if that cannot be read.
    pub(in crate::router) fn loaded(store: &dyn MailboxStore, pause_after: u8) -> Self {
        let messages = match store.load() {
            Ok(saved) => Self::new(saved, pause_after),
            Err(e) => {
                tracing::warn!(error = %e, "could not load the messages between agents; starting empty");
                Self::unread(pause_after)
            }
        };
        Self {
            file_name: store.file(),
            ..messages
        }
    }

    /// The messages of a server that could not read the saved ones ([`cannot_read`](Self::cannot_read)).
    pub(in crate::router) fn unread(pause_after: u8) -> Self {
        let mut messages = Self::new(SavedMailbox::default(), pause_after);
        messages.cannot_read();
        messages
    }

    /// The saved messages cannot be read, and with them what the user stopped or turned off: every pair asks first, and
    /// the user is told. Called before any agent is followed.
    pub(in crate::router) fn cannot_read(&mut self) {
        self.ask_every_pair();
        self.file = File::Unread;
    }

    /// What to tell the user if the saved messages could not be read; once.
    pub(super) fn take_lost(&mut self) -> Option<String> {
        if self.file != File::Unread {
            return None;
        }
        self.file = File::Kept;
        let kept = self.file_name.as_ref().map_or_default(|name| {
            format!(
                " The file it could not read is kept beside {name}: its name has \".unread-\" or \".corrupt-\" and a \
                 number at the end."
            )
        });
        Some(format!("{MESSAGES_LOST}{kept}"))
    }

    /// The older server saved the messages once more, as `saved`, after this one read them. Called before any agent is
    /// followed.
    pub(in crate::router) fn reload(&mut self, saved: SavedMailbox) {
        self.file = File::with(&saved);
        self.mailbox = Mailbox::restore(saved, self.pause_after);
    }

    /// This server goes on with an older copy of the messages than the last. Called before any agent is followed.
    pub(in crate::router) fn ask_every_pair(&mut self) {
        self.mailbox.ask_every_pair();
    }

    /// Changes the limit of every pair ([`Mailbox::set_pause_after`]).
    pub(in crate::router) fn set_pause_after(&mut self, n: u8) {
        self.pause_after = n;
        self.mailbox.set_pause_after(n);
    }

    /// Whether the control socket is open now, as its thread said.
    pub(in crate::router) fn socket_open(&mut self, open: bool) {
        self.no_socket = !open;
        self.feed.stale = true;
    }

    /// Notes a change that has to be saved, that windows may show and that a notice may be due for.
    pub(super) fn touch(&mut self) {
        self.stale = true;
        self.unsaved = true;
        self.feed.stale = true;
    }

    /// Hands the messages that changed to the next save and to the feed.
    pub(super) fn collect_changes(&mut self) {
        let changed = self.mailbox.take_changes();
        if !changed.is_empty() {
            self.unsaved = true;
            self.feed.note(changed);
        }
    }

    /// What to save, if something changed since the last time and messages were ever used here.
    pub(in crate::router) fn take_unsaved(&mut self) -> Option<SavedMailbox> {
        self.collect_changes();
        if self.phase == Phase::Frozen || !std::mem::take(&mut self.unsaved) {
            return None;
        }
        let used = self.kinds.values().any(|k| k.on)
            || !self.mailbox.messages().is_empty()
            || self.mailbox.pairs().next().is_some();
        if used && self.file == File::None {
            self.file = File::Kept;
        }
        (self.file != File::None).then(|| self.mailbox.saved())
    }

    /// The same, changed or not: an earlier save may have failed.
    pub(in crate::router) fn take_all(&mut self) -> Option<SavedMailbox> {
        self.unsaved = true;
        self.take_unsaved()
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

    /// Whether a window shows what agents are called, and not only an agent that asks.
    pub(in crate::router) fn shows_names(&self) -> bool {
        self.feed.is_watched() || !self.questions.is_empty()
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
        self.feed.stale = true;
        let same = self.agents.get(&t).filter(|a| a.adapter == adapter);
        let process = same.and_then(|a| a.process);
        if same.is_none() && self.agents.contains_key(&t) {
            // The new one may not be followed, so the mailbox would not learn of it.
            self.agent_left(t, now);
        }
        self.agents.insert(
            t,
            Agent {
                adapter,
                name,
                detected: true,
                process,
                session: None,
                unsaid: false,
                exited: false,
                missing: MissingWaiter::default(),
                turns: Turns::default(),
                seen: None,
            },
        );
    }

    /// No agent is in front of terminal `t` any more. With its process known it is only stopped, until that ends.
    pub(super) fn ended(&mut self, t: TerminalId, now: UnixMillis) {
        let Some(a) = self.agents.get_mut(&t) else {
            return;
        };
        a.detected = false;
        if a.process.is_none() {
            self.agent_left(t, now);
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
        a.missing = MissingWaiter::default();
        a.turns = Turns::default();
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

    /// The agent in terminal `t` has gone, with its process if that was known.
    fn agent_left(&mut self, t: TerminalId, now: UnixMillis) {
        self.withdraw(
            now,
            Withdrawal::AgentExited,
            Some(&Refusal::exited()),
            |q| q.terminal == t,
        );
        self.withdraw_about(
            &[t],
            (Withdrawal::AgentExited, &Refusal::receiver_exited()),
            now,
        );
        // Only its own waiter: one of another process can be the next agent's, which is not seen yet.
        if let Some(old) = self.agents.remove(&t).and_then(|a| a.process) {
            self.end_process(t, old, now);
        }
        self.mailbox.agent_left(t);
        self.touch();
    }

    /// Lets go of what the connections of terminal `t`'s agent process `old` wait for.
    fn end_process(&mut self, t: TerminalId, old: AgentProcess, now: UnixMillis) {
        self.withdraw(
            now,
            Withdrawal::AgentExited,
            Some(&Refusal::exited()),
            |q| q.terminal == t && q.process.is_none_or(|p| p == old),
        );
        self.withdraw_about(
            &[t],
            (Withdrawal::AgentExited, &Refusal::receiver_exited()),
            now,
        );
        self.waiters
            .dismiss(&Refusal::exited(), |w| w.terminal == t && w.process == old);
    }

    /// Whether the agent in terminal `t` has to start again before it can use messages.
    pub(super) fn needs_restart(&mut self, t: TerminalId, needed: bool) {
        let changed = if needed {
            self.restarts.insert(t)
        } else {
            self.restarts.remove(&t)
        };
        self.feed.stale |= changed;
    }

    pub(super) fn session(&mut self, t: TerminalId, session: Option<AgentSessionId>) {
        if let Some(a) = self.agents.get_mut(&t) {
            a.exited &= session.is_none();
            a.unsaid &= a.session == session;
            if a.session != session {
                a.turns.session_changed();
            }
            a.session = session;
            self.feed.stale = true;
        }
    }

    /// Whether the session `session` of the agent in terminal `t` has a conversation.
    pub(super) fn conversation(&mut self, t: TerminalId, session: &AgentSessionId, exists: bool) {
        if let Some(a) = self.agents.get_mut(&t)
            && a.session.as_ref() == Some(session)
        {
            a.unsaid = !exists;
            self.feed.stale = true;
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
        name: &str,
        tab_name: Option<String>,
        now: UnixMillis,
    ) {
        let Some(a) = self.agents.get_mut(&t) else {
            return;
        };
        let seen = SeenAgent {
            adapter: a.adapter.clone(),
            agent_name: a.name.clone(),
            // Without the mark that changes while an agent works, or each change would be one to save.
            name: clean_name(name),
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
        let wakes_session = self.kinds.get(&a.adapter).is_some_and(|k| !k.waits);
        let new = a.session.clone().filter(|_| wakes_session);
        let old = self.mailbox.party_at(t).and_then(|p| p.session.clone());
        let p = self.mailbox.agent_seen(seen, now);
        if new.is_some() && old.is_some() && old != new {
            // The notice went to the session before, which shows no more. What that has not read is for this one.
            self.mailbox.notice_lost(p);
        }
        self.forget_sessions_shown_elsewhere();
        self.touch();
        let Some(process) = process else {
            return;
        };
        if self.waiters.take_lost(t) == Some(process) {
            self.mailbox.notice_lost(p);
        }
        // They waited for an agent that turned out to be another process.
        self.waiters.dismiss(&Refusal::not_the_agent(), |w| {
            w.terminal == t && w.process != process
        });
    }

    /// An agent keeps the last session it was seen with while it shows none, as for a moment in a rename. It does not
    /// when another terminal's agent has that session now, or a message for one would reach the other. One stopped behind
    /// its shell is no different: it has the session it showed last, if any.
    fn forget_sessions_shown_elsewhere(&mut self) {
        let shows_none = self.agents.iter().filter(|(_, a)| a.session.is_none());
        let taken: Vec<PartyId> = shows_none
            .filter_map(|(t, a)| {
                let p = self.mailbox.party_at(*t)?;
                let kept = p.session.as_ref().filter(|_| p.adapter == a.adapter)?;
                let mut others = self.agents.values().filter(|o| o.adapter == a.adapter);
                others
                    .any(|o| o.session.as_ref() == Some(kept))
                    .then_some(p.id)
            })
            .collect();
        for p in taken {
            self.mailbox.forget_session(p);
            self.mailbox.notice_lost(p);
        }
    }

    /// Terminal `t` closed.
    pub(in crate::router) fn terminal_closed(&mut self, t: TerminalId, now: UnixMillis) {
        self.agents.remove(&t);
        self.restarts.remove(&t);
        self.waiters.forget(t);
        self.withdraw(
            now,
            Withdrawal::AgentExited,
            Some(&Refusal::exited()),
            |q| q.terminal == t,
        );
        self.withdraw_about(
            &[t],
            (Withdrawal::AgentExited, &Refusal::receiver_exited()),
            now,
        );
        self.waiters
            .dismiss(&Refusal::exited(), |w| w.terminal == t);
        // Before a restart nothing is told: the same sessions come back after it.
        if self.phase != Phase::Frozen {
            self.mailbox.terminal_closed(t, now);
            self.touch();
        }
    }

    /// Messages between agents of kind `adapter` work as `kind` says from now on. While they are off, its agents are not
    /// in the mailbox, as if they had exited: what waits for them stays. The agent host drops their wakes, so what those
    /// announced waits for a notice again.
    pub(super) fn set_kind(&mut self, adapter: AdapterId, kind: Kind, now: UnixMillis) {
        if !kind.on {
            let terminals: Vec<TerminalId> = self
                .agents
                .iter()
                .filter(|(_, a)| a.adapter == adapter)
                .map(|(t, _)| *t)
                .collect();
            let off = Refusal::kind_off();
            self.withdraw(now, Withdrawal::TurnedOff, Some(&off), |q| {
                terminals.contains(&q.terminal)
            });
            self.withdraw_about(
                &terminals,
                (Withdrawal::TurnedOff, &Refusal::receiver_off()),
                now,
            );
            self.waiters
                .dismiss(&off, |w| terminals.contains(&w.terminal));
            self.wakes_lost(|t| terminals.contains(&t));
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

    /// Ends the questions `which` picks unanswered, for the reason `why`, and tells each one's connection `tell` unless
    /// that has ended.
    pub(super) fn withdraw(
        &mut self,
        now: UnixMillis,
        why: Withdrawal,
        tell: Option<&Refusal>,
        which: impl Fn(&OpenQuestion) -> bool,
    ) {
        let ended: Vec<OpenQuestion> = self
            .questions
            .extract_if(|_, q| which(q))
            .map(|(_, q)| q)
            .collect();
        for q in ended {
            // Its message may have failed before, which is no error here: nothing is to be sent.
            let _ = self.mailbox.answer(q.id, Answer::Withdrawn(why), now);
            if let Some(tell) = tell {
                let _ = q.reply.send(tell.reply());
            }
            self.touch();
        }
    }

    /// [`withdraw`](Self::withdraw)s the questions about the agents in `terminals`, for those that ask. Call it while the
    /// mailbox still has the agents there. Before a restart they stay: the same agents come back after it.
    pub(super) fn withdraw_about(
        &mut self,
        terminals: &[TerminalId],
        (why, tell): (Withdrawal, &Refusal),
        now: UnixMillis,
    ) {
        if self.phase == Phase::Frozen {
            return;
        }
        let about_them: Vec<QuestionId> = self
            .questions
            .values()
            .filter_map(|q| {
                let (_, to) = self.mailbox.asked_about(q.id)?;
                let t = self.mailbox.party(to)?.terminal?;
                terminals.contains(&t).then_some(q.id)
            })
            .collect();
        self.withdraw(now, why, Some(tell), |q| about_them.contains(&q.id));
    }

    /// Ends the questions whose connection has ended.
    pub(in crate::router) fn withdraw_gone(&mut self, now: UnixMillis) {
        if !self.questions.is_empty() {
            self.withdraw(now, Withdrawal::Unanswered, None, |q| is_gone(&q.gone));
        }
    }

    // The replies that carried messages.

    /// `connection` was given the messages `ids`. Remembered until it is certain that they arrived.
    pub(super) fn keep_reading(
        &mut self,
        connection: ConnectionId,
        ids: Vec<MessageId>,
        gone: Receiver<()>,
    ) {
        if ids.is_empty() {
            return;
        }
        let ended = self.readings.iter().filter(|r| is_gone(&r.gone)).count();
        let mut excess = ended.saturating_sub(MAX_ENDED_READINGS);
        self.readings.retain(|r| {
            let drop = excess > 0 && is_gone(&r.gone);
            excess -= usize::from(drop);
            !drop
        });
        self.readings.push(Reading {
            connection,
            messages: ids,
            gone,
        });
    }

    /// The messages `ids` never reached their reader.
    pub(super) fn reading_lost(&mut self, ids: &[MessageId], now: UnixMillis) {
        self.mailbox.read_lost(ids, now);
        self.touch();
    }

    /// The last reply on `connection` was not written.
    pub(super) fn undelivered(&mut self, connection: ConnectionId, now: UnixMillis) {
        let i = self
            .readings
            .iter()
            .position(|r| r.connection == connection);
        if let Some(i) = i {
            let lost = self.readings.remove(i);
            self.reading_lost(&lost.messages, now);
        }
        self.notice_undelivered(connection);
    }
}
