//! What windows are told of the messages: each agent's own part, which goes with its terminal's view, and the feed of
//! every message, which only a window that subscribed gets.
//!
//! Both are made at the end of a turn that changed something, never per status change or per message. While no window
//! subscribes, the feed is not made and nothing is remembered for it. A subscriber gets everything once, then the
//! changes: all subscribers have been told the same after each turn, so what was told last is kept once.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use witty_agents::AgentCmd;
use witty_core::messaging::{MessageId, PartyId, QuestionId, SendError, Sender, Withdrawal};
use witty_core::{MessagingChange, Model, TerminalId, WindowId, shell_line};
use witty_protocol::convert::{adapter_id, message_view, party_view};
use witty_protocol::{
    AgentMessageView, KindChangeView, KindView, MAX_AGENT_MESSAGES, MAX_MESSAGES_PART,
    MessagesStateView, MessagesView, PairView, PartyView, ServerMsg, WireName, WireText, WireVec,
};

use super::replies::{NO_SESSION_YET, NO_SOCKET, NO_WAITER, Refusal};
use super::state::{Agent, Messages};
use crate::router::Router;
use crate::router::agents::Agents;
use crate::router::view_pace::ViewCause;

/// What an agent is called that a question is about and that the mailbox no longer has.
const ANOTHER_AGENT: &str = "another agent";

/// What each terminal's agent has to do with messages, as its view says. Kept, so that a view costs a lookup.
#[derive(Default)]
pub(crate) struct MessageViews(HashMap<TerminalId, MessagesView>);

impl MessageViews {
    /// The part of the agent in terminal `t`.
    pub(crate) fn of(&self, t: TerminalId) -> MessagesView {
        self.0.get(&t).cloned().unwrap_or_default()
    }

    /// Whether the user is asked in terminal `t` whether its agent may go on.
    pub(crate) fn asks(&self, t: TerminalId) -> bool {
        self.0.get(&t).is_some_and(|v| v.asking.is_some())
    }
}

/// Why messages wait for an agent.
pub(super) enum Hindrance {
    /// It started before messages were turned on, and has to start again.
    Restart,
    /// For another reason, in words for its user and for other agents.
    Other(&'static str),
}

/// How the user starts an agent again.
pub(super) struct Restart {
    pub(super) command: String,
    /// The terminal ends with the program that it was started for, so the command has to run in another tab.
    pub(super) other_tab: bool,
}

/// How the agent `a` in terminal `t` is started again.
pub(super) fn restart(agents: &Agents, model: &Model, t: TerminalId, a: &Agent) -> Restart {
    let argv = agents.restart_command(&a.adapter, a.resumable());
    Restart {
        command: argv.map_or_else(String::new, |argv| shell_line(&argv)),
        other_tab: model.terminal(t).is_some_and(|i| !i.launched.is_empty()),
    }
}

/// What the subscribers were told last, and what changed since.
#[derive(Default)]
pub(super) struct Feed {
    /// Something changed that a view or the feed may show.
    pub(super) stale: bool,
    /// A window subscribes, or did at the last change.
    watched: bool,
    /// A window subscribed and has been told nothing yet.
    fresh: bool,
    changed: BTreeSet<MessageId>,
    parties: HashMap<PartyId, PartyView>,
    pairs: Vec<PairView>,
    kinds: Vec<KindView>,
    /// How often it was made.
    #[cfg(test)]
    built: usize,
}

impl Feed {
    /// Notes the messages `ids` as changed.
    pub(super) fn note(&mut self, ids: Vec<MessageId>) {
        self.stale = true;
        if self.watched {
            self.changed.extend(ids);
        }
    }

    pub(super) fn is_watched(&self) -> bool {
        self.watched
    }

    /// Nobody subscribes any more.
    fn forget(&mut self) {
        self.watched = false;
        self.changed.clear();
        self.parties.clear();
        self.pairs.clear();
        self.kinds.clear();
    }
}

fn change_view(change: MessagingChange) -> KindChangeView {
    match change {
        MessagingChange::TurningOn => KindChangeView::TurningOn,
        MessagingChange::TurningOff => KindChangeView::TurningOff,
    }
}

/// What to tell the subscribers.
struct Told {
    messages: Vec<AgentMessageView>,
    dropped: Vec<u64>,
    pairs: Vec<PairView>,
    kinds: Vec<KindView>,
}

impl Told {
    /// As messages of at most [`MAX_MESSAGES_PART`] each, at least one.
    fn into_parts(self, reset: bool) -> Vec<ServerMsg> {
        let mut messages = self.messages.into_iter();
        let mut dropped = self.dropped.into_iter();
        let mut parts = Vec::new();
        while parts.is_empty() || messages.len() > 0 || dropped.len() > 0 {
            parts.push(ServerMsg::AgentMessages {
                reset: reset && parts.is_empty(),
                messages: WireVec::cut(messages.by_ref().take(MAX_MESSAGES_PART).collect()),
                dropped: WireVec::cut(dropped.by_ref().take(MAX_AGENT_MESSAGES).collect()),
                pairs: WireVec::cut(self.pairs.clone()),
                kinds: WireVec::cut(self.kinds.clone()),
            });
        }
        parts
    }
}

impl Messages {
    #[cfg(test)]
    pub(super) fn feeds_built(&self) -> usize {
        self.feed.built
    }

    /// Makes every agent's part anew. Gives the terminals where it is another now. `restart` says how the agent in a
    /// terminal is started again.
    fn update_views(&mut self, restart: impl Fn(TerminalId, &Agent) -> Restart) -> Vec<TerminalId> {
        let mut counts: HashMap<TerminalId, u32> = HashMap::new();
        if !self.agents.is_empty() {
            let terminal = |p| self.mailbox.party(p)?.terminal;
            for m in self.mailbox.messages() {
                let to = terminal(m.to);
                let from = match m.from {
                    Sender::Agent(p) => terminal(p),
                    Sender::Witty => None,
                };
                for t in to.into_iter().chain(from.filter(|_| from != to)) {
                    *counts.entry(t).or_default() += 1;
                }
            }
        }
        let views: HashMap<TerminalId, MessagesView> = self
            .agents
            .iter()
            .map(|(&t, a)| {
                let asks = self.asks_about(t);
                let view = MessagesView {
                    count: counts.get(&t).copied().unwrap_or_default(),
                    state: self.state_view(t, a, &restart),
                    question: asks.as_ref().map_or(0, |(q, _)| q.get()),
                    asking: asks.map(|(_, name)| WireName::cut(name)),
                };
                (t, view)
            })
            .collect();
        let old = std::mem::replace(&mut self.views.0, views);
        let new = &self.views;
        let gone = old.keys().filter(|t| !new.0.contains_key(t));
        new.0
            .keys()
            .chain(gone)
            .filter(|&t| old.get(t).cloned().unwrap_or_default() != new.of(*t))
            .copied()
            .collect()
    }

    fn state_view(
        &self,
        t: TerminalId,
        a: &Agent,
        restart: impl Fn(TerminalId, &Agent) -> Restart,
    ) -> MessagesStateView {
        if !self.kinds.get(&a.adapter).is_some_and(|k| k.on) {
            return MessagesStateView::Off;
        }
        if self.mailbox.party_at(t).is_some_and(|p| !p.enabled) {
            return MessagesStateView::TurnedOff;
        }
        match self.hindrance(t, a) {
            None => MessagesStateView::On,
            Some(Hindrance::Restart) => {
                let how = restart(t, a);
                MessagesStateView::NeedsRestart {
                    command: WireText::cut(how.command),
                    other_tab: how.other_tab,
                }
            }
            Some(Hindrance::Other(why)) => MessagesStateView::NotYet {
                why: WireText::cut(why),
            },
        }
    }

    /// Why messages for the agent in terminal `t`, whose kind has them on, wait for now.
    pub(super) fn hindrance(&self, t: TerminalId, a: &Agent) -> Option<Hindrance> {
        let waits = self.kinds.get(&a.adapter)?.waits;
        if self.restarts.contains(&t) {
            Some(Hindrance::Restart)
        } else if self.no_socket {
            Some(Hindrance::Other(NO_SOCKET))
        } else if !waits && a.session.is_none() {
            Some(Hindrance::Other(NO_SESSION_YET))
        } else if a.missing.is_told() {
            Some(Hindrance::Other(NO_WAITER))
        } else {
            None
        }
    }

    /// The oldest question open in terminal `t`, and the agent it is about.
    fn asks_about(&self, t: TerminalId) -> Option<(QuestionId, String)> {
        let here = self.questions.values().filter(|q| q.terminal == t);
        let q = here.map(|q| q.id).min()?;
        let to = self.pair_asked_about(q).map(|(_, to)| to);
        let name = to.and_then(|p| self.mailbox.party(p));
        let name = name.map_or_else(|| ANOTHER_AGENT.to_owned(), |p| p.name.clone());
        Some((q, name))
    }

    /// The two agents of question `q`, while they are two: one that turns out to be the other makes them one.
    fn pair_asked_about(&self, q: QuestionId) -> Option<(PartyId, PartyId)> {
        self.mailbox.asked_about(q).filter(|(from, to)| from != to)
    }

    /// The pairs that are stopped or asked about, these first.
    pub(super) fn pair_views(&self) -> Vec<PairView> {
        let mut pairs: BTreeMap<(PartyId, PartyId), PairView> = BTreeMap::new();
        let mut pair = |a: PartyId, b: PartyId, change: &dyn Fn(&mut PairView)| {
            let (a, b) = (a.min(b), a.max(b));
            change(pairs.entry((a, b)).or_insert_with(|| PairView {
                a: a.get(),
                b: b.get(),
                ..PairView::default()
            }));
        };
        for q in self.questions.values() {
            if let Some((from, to)) = self.pair_asked_about(q.id) {
                pair(from, to, &|p| p.asking = Some(q.terminal.into()));
            }
        }
        for p in self.mailbox.pairs().filter(|p| p.stopped.is_some()) {
            pair(p.a, p.b, &|p| p.stopped = true);
        }
        for p in self.mailbox.pairs() {
            if let Some(asked) = pairs.get_mut(&(p.a, p.b)).filter(|v| v.asking.is_some()) {
                asked.without_user = (!p.answer_may_be_lost()).then_some(p.count);
            }
        }
        let mut pairs: Vec<PairView> = pairs.into_values().collect();
        pairs.sort_by_key(|p| p.asking.is_none());
        pairs
    }

    /// Every kind that can exchange messages, by its id.
    fn kind_views(&self) -> Vec<KindView> {
        let mut kinds: Vec<KindView> = self
            .kinds
            .iter()
            .map(|(id, kind)| KindView {
                adapter: WireText::cut(id.as_str()),
                name: self.kind_names.get(id).cloned().unwrap_or_default(),
                on: kind.on,
                change: kind.change.map(change_view),
            })
            .collect();
        kinds.sort_by(|a, b| a.adapter.cmp(&b.adapter));
        kinds
    }

    /// The agents of every kept message as they are now, and the messages by which the subscribers learn of those that
    /// changed: the newest of each.
    fn party_changes(&self) -> (HashMap<PartyId, PartyView>, Vec<MessageId>) {
        let mut parties: HashMap<PartyId, PartyView> = HashMap::new();
        let mut again = Vec::new();
        for m in self.mailbox.messages().iter().rev() {
            let from = match m.from {
                Sender::Agent(p) => Some(p),
                Sender::Witty => None,
            };
            for p in from.into_iter().chain([m.to]) {
                if parties.contains_key(&p) {
                    continue;
                }
                let Some(view) = self.mailbox.party(p).map(party_view) else {
                    continue;
                };
                if self.feed.parties.get(&p).is_some_and(|old| *old != view) {
                    again.push(m.id);
                }
                parties.insert(p, view);
            }
        }
        (parties, again)
    }

    /// What changed since the subscribers were told last, if anything. They count as told.
    fn take_feed_changes(&mut self) -> Option<Told> {
        #[cfg(test)]
        {
            self.feed.built += 1;
        }
        let (parties, again) = self.party_changes();
        let (pairs, kinds) = (self.pair_views(), self.kind_views());
        let mut changed = std::mem::take(&mut self.feed.changed);
        changed.extend(again);
        let same = changed.is_empty() && pairs == self.feed.pairs && kinds == self.feed.kinds;
        self.feed.parties = parties;
        self.feed.pairs.clone_from(&pairs);
        self.feed.kinds.clone_from(&kinds);
        if same {
            return None;
        }
        let mut told = Told {
            messages: Vec::new(),
            dropped: Vec::new(),
            pairs,
            kinds,
        };
        for id in changed {
            match self.mailbox.message(id) {
                Some(m) => told.messages.push(message_view(&self.mailbox, m)),
                None => told.dropped.push(id.get()),
            }
        }
        Some(told)
    }

    /// Everything, as the subscribers were told last ([`take_feed_changes`](Self::take_feed_changes) comes first). The
    /// newest message first: a window that draws between two parts has the newest conversation then.
    fn whole_feed(&self) -> Told {
        let messages = self.mailbox.messages().iter().rev();
        Told {
            messages: messages.map(|m| message_view(&self.mailbox, m)).collect(),
            dropped: Vec::new(),
            pairs: self.feed.pairs.clone(),
            kinds: self.feed.kinds.clone(),
        }
    }
}

impl Router {
    /// Whether the user is asked in terminal `t` whether its agent may go on. Not while the agent is behind the shell:
    /// its question is not on the screen then, and no view has the agent.
    pub(in crate::router) fn asks_user(&self, t: TerminalId) -> bool {
        self.messages.asks_in(t)
            && self
                .model
                .terminal(t)
                .is_some_and(|info| info.detected.is_some())
    }

    /// Tells the windows what this turn changed. It costs two looks in a turn that changed nothing.
    pub(in crate::router) fn publish_messages(&mut self) {
        self.messages.collect_changes();
        let changed = std::mem::take(&mut self.messages.feed.stale);
        if changed {
            let (agents, model) = (&self.agents, &self.model);
            let how = |t: TerminalId, a: &Agent| restart(agents, model, t, a);
            let terminals = self.messages.update_views(how);
            if !terminals.is_empty() {
                self.status_changed(&terminals, ViewCause::Immediate);
            }
        }
        let fresh = std::mem::take(&mut self.messages.feed.fresh);
        if fresh || (changed && self.messages.feed.watched) {
            self.publish_feed();
        }
    }

    fn publish_feed(&mut self) {
        let (fresh, told) = self.connections.message_subscribers();
        if fresh.is_empty() && told.is_empty() {
            self.messages.feed.forget();
            return;
        }
        if let Some(changes) = self.messages.take_feed_changes()
            && !told.is_empty()
        {
            self.tell(&told, changes.into_parts(false));
        }
        if !fresh.is_empty() {
            let whole = self.messages.whole_feed();
            self.tell(&fresh, whole.into_parts(true));
        }
    }

    fn tell(&mut self, windows: &[WindowId], parts: Vec<ServerMsg>) {
        for part in parts {
            for w in windows {
                self.connections.send(*w, part.clone());
            }
        }
    }

    // What windows ask. Any of them may: the messages belong to no workspace.

    /// Window `w` starts or stops receiving the messages.
    pub(in crate::router) fn subscribe_messages(&mut self, w: WindowId, on: bool) {
        self.connections.subscribe_messages(w, on);
        if on {
            self.messages.feed.watched = true;
            self.messages.feed.fresh = true;
            self.follow_agents();
        }
    }

    /// The user stops the pair `a` and `b`, or lets it go on.
    pub(in crate::router) fn set_pair_stopped(&mut self, a: u64, b: u64, stopped: bool) {
        let (a, b) = (PartyId::from(a), PartyId::from(b));
        self.messages.mailbox.set_pair_stopped(a, b, stopped);
        self.messages.touch();
    }

    /// The user discards message `id`, if nobody has read it.
    pub(in crate::router) fn discard_message(&mut self, id: u64) {
        if self.messages.mailbox.discard(MessageId::from(id)) {
            self.messages.touch();
        }
    }

    /// The user turns messages on or off for the agent in terminal `t`. The questions it asks, and those about it, end
    /// with them.
    pub(in crate::router) fn set_terminal_messages(&mut self, t: TerminalId, on: bool) {
        let Some(p) = self.messages.mailbox.party_at(t).map(|p| p.id) else {
            return;
        };
        self.messages.mailbox.set_enabled(p, on);
        if !on {
            let off = Refusal::from(SendError::TurnedOff);
            let now = self.now.unix_ms;
            self.messages
                .withdraw(now, Withdrawal::TurnedOff, Some(&off), |q| q.terminal == t);
            self.messages.withdraw_about(
                &[t],
                (Withdrawal::TurnedOff, &Refusal::receiver_off()),
                now,
            );
        }
        self.messages.touch();
    }

    /// The user turns messages on or off for a kind of agent in window `w`. The agent host does it, and says what they
    /// are then. Before it turns them on, it asks the user there.
    pub(in crate::router) fn wish_messages(&mut self, w: WindowId, adapter: &str, on: bool) {
        let known = adapter_id(adapter).filter(|a| self.messages.kinds.contains_key(a));
        let Some(adapter) = known else {
            return;
        };
        self.report_first_foregrounds();
        if on {
            self.agents
                .send(AgentCmd::AskMessages { adapter, window: w });
        } else {
            self.withdraw_messages_question(&adapter);
            self.agents.send(AgentCmd::TurnMessagesOff { adapter });
        }
    }

    /// Tells the agent host what is in front in each terminal that no poll has looked at, as right after an upgrade: it
    /// sets an agent up with the program that runs there.
    fn report_first_foregrounds(&mut self) {
        for (t, h) in self.terminals.iter() {
            if !self.agents.knows_foreground(t) {
                let pid = h.foreground_pid();
                let shell = self.status.board().shell_owns(t, pid, h);
                self.agents.foreground(t, pid, shell);
            }
        }
    }
}
