//! Messages between agents in different terminals: who can be addressed, what waits for whom, and the
//! limit after which a pair of agents needs the user (ADR-0022).
//!
//! Pure: the caller passes the wall-clock time and tells the [`Mailbox`] what it sees (agents, keys,
//! closed terminals). Nothing here is sent anywhere. The caller wakes the parties that
//! [`Mailbox::due_notices`] names, asks the user the [`Question`] that a send returned, and saves
//! [`Mailbox::saved`].
//!
//! A message belongs to a [`Party`], one agent, and not to its terminal. See [`Mailbox::agent_seen`]
//! for how an agent is followed.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::ids::{IdGen, TerminalId};
use crate::time::UnixMillis;

mod follow;
mod message;
mod notice;
mod pair;
mod party;
mod saved;
mod upkeep;

pub use message::{
    AgentMessage, Answer, Delivery, MessageId, Question, QuestionId, SendError, SendOutcome,
    Sender, Undelivered,
};
pub use pair::{Pair, PairStop};
pub use party::{AgentProcess, Party, PartyId, SeenAgent};
pub use saved::SavedMailbox;

use party::Entry;

/// Longest message text, in bytes.
pub const MAX_MESSAGE_TEXT: usize = 16 * 1024;
/// Most unread messages one agent holds from other agents.
pub const MAX_UNREAD: usize = 20;
/// Most messages kept, whatever their state.
pub const MAX_KEPT_MESSAGES: usize = 500;
/// Longest reason kept for a failed wake, in characters.
pub const MAX_WAKE_REASON: usize = 256;

/// An open question. The held message says between whom.
#[derive(Debug)]
struct Held {
    id: QuestionId,
    message: MessageId,
}

/// Every message, the agents they are between, and what the user allowed.
///
/// Invariants, between calls: the parties of every message and pair are known, and `messages` is in id
/// order. A [`Delivery::NotSent`] message has one open question, its sender is open, and a pair has at
/// most one. A party that is not open never has the session of exactly one that is.
#[derive(Debug)]
pub struct Mailbox {
    pause_after: u8,
    party_ids: IdGen,
    message_ids: IdGen,
    question_ids: IdGen,
    parties: BTreeMap<PartyId, Entry>,
    messages: Vec<AgentMessage>,
    /// By the two ids in order.
    pairs: BTreeMap<(PartyId, PartyId), Pair>,
    questions: Vec<Held>,
    /// The user's last key in each terminal, while it can still hold a notice.
    last_keys: BTreeMap<TerminalId, UnixMillis>,
    changed: BTreeSet<MessageId>,
}

impl Mailbox {
    /// An empty mailbox whose pairs pause after `pause_after` messages.
    #[must_use]
    pub fn new(pause_after: u8) -> Self {
        Self {
            pause_after,
            party_ids: IdGen::new(),
            message_ids: IdGen::new(),
            question_ids: IdGen::new(),
            parties: BTreeMap::new(),
            messages: Vec::new(),
            pairs: BTreeMap::new(),
            questions: Vec::new(),
            last_keys: BTreeMap::new(),
            changed: BTreeSet::new(),
        }
    }

    /// Changes the limit. Counts stay, so it applies from the next message on.
    pub fn set_pause_after(&mut self, n: u8) {
        self.pause_after = n;
    }

    /// The message `id`, unless it was dropped.
    #[must_use]
    pub fn message(&self, id: MessageId) -> Option<&AgentMessage> {
        self.index(id).map(|i| &self.messages[i])
    }

    /// Every message kept, oldest first.
    #[must_use]
    pub fn messages(&self) -> &[AgentMessage] {
        &self.messages
    }

    /// The pairs that have a count or a stop.
    pub fn pairs(&self) -> impl Iterator<Item = &Pair> {
        self.pairs.values()
    }

    /// The questions the user has not answered yet.
    pub fn questions(&self) -> impl Iterator<Item = Question> {
        self.questions.iter().filter_map(|q| self.question(q))
    }

    /// Sends `text` from one open agent to another.
    ///
    /// # Errors
    /// Any [`SendError`] but `Ambiguous`, `UnknownMessage` and `SenderGone`. Nothing is kept of a
    /// refused message.
    pub fn send(
        &mut self,
        from: PartyId,
        to: PartyId,
        text: String,
        now: UnixMillis,
    ) -> Result<SendOutcome, SendError> {
        self.submit(from, to, text, None, now)
    }

    /// Answers message `to`, which `from` received from another agent.
    ///
    /// # Errors
    /// `UnknownMessage` if `from` never received such a message from an agent, `SenderGone` if its
    /// sender is not open now, else as [`send`](Self::send).
    pub fn reply(
        &mut self,
        from: PartyId,
        to: MessageId,
        text: String,
        now: UnixMillis,
    ) -> Result<SendOutcome, SendError> {
        let sender = self
            .message(to)
            .filter(|m| m.to == from && (m.state.is_unread() || m.state == Delivery::Read))
            .and_then(|m| match m.from {
                Sender::Agent(p) => Some(p),
                Sender::Witty => None,
            })
            .ok_or(SendError::UnknownMessage)?;
        if !self.is_open(sender) {
            return Err(SendError::SenderGone);
        }
        self.submit(from, sender, text, Some(to), now)
    }

    fn submit(
        &mut self,
        from: PartyId,
        to: PartyId,
        text: String,
        reply_to: Option<MessageId>,
        now: UnixMillis,
    ) -> Result<SendOutcome, SendError> {
        if from == to {
            return Err(SendError::ToSelf);
        }
        if text.trim().is_empty() {
            return Err(SendError::Empty);
        }
        if text.len() > MAX_MESSAGE_TEXT {
            return Err(SendError::TooLong);
        }
        self.may_write(from, to)?;
        let (count, stopped) = self
            .pairs
            .get(&pair::key(from, to))
            .map_or((0, false), |p| (p.count, p.stopped.is_some()));
        if stopped {
            return Err(SendError::PairStopped);
        }
        if self.is_asking(from, to) {
            return Err(SendError::AlreadyAsking);
        }
        if self.mail_from_agents(to) >= MAX_UNREAD {
            return Err(SendError::MailboxFull);
        }
        let ask = count >= u32::from(self.pause_after);
        let state = if ask {
            Delivery::NotSent
        } else {
            Delivery::Waiting
        };
        let message = self.message_ids.next();
        self.add(AgentMessage {
            id: message,
            from: Sender::Agent(from),
            to,
            text: text.clone(),
            at: now,
            reply_to,
            state,
        });
        let outcome = if ask {
            let id = self.question_ids.next();
            self.questions.push(Held { id, message });
            SendOutcome::Ask(Question { id, from, to, text })
        } else {
            self.pair_mut(from, to).count += 1;
            SendOutcome::Sent(message)
        };
        self.tidy();
        Ok(outcome)
    }

    /// Whether both agents are open and may exchange messages.
    fn may_write(&self, from: PartyId, to: PartyId) -> Result<(), SendError> {
        if !self.is_open(from) || !self.is_open(to) {
            return Err(SendError::UnknownAgent);
        }
        let on = |p| self.party(p).is_some_and(|p| p.enabled);
        if on(from) && on(to) {
            Ok(())
        } else {
            Err(SendError::TurnedOff)
        }
    }

    /// Whether the user's Yes may continue the pair.
    fn may_continue(&self, from: PartyId, to: PartyId) -> Result<(), SendError> {
        self.may_write(from, to)?;
        match self.pairs.get(&pair::key(from, to)).and_then(|p| p.stopped) {
            Some(PairStop::View) => Err(SendError::PairStopped),
            Some(PairStop::Asked(_)) | None => Ok(()),
        }
    }

    /// Unread messages to `p` from agents, with those held for a question: a held one keeps its
    /// place. Messages from Witty are left out, so a full mailbox still learns of a failure.
    fn mail_from_agents(&self, p: PartyId) -> usize {
        self.messages
            .iter()
            .filter(|m| m.to == p && m.from != Sender::Witty && !m.state.is_settled())
            .count()
    }

    /// Ends question `q`. `Continue` sends the held message, returns its id and starts the pair's
    /// count again with it. The other answers send nothing and return `None`.
    ///
    /// # Errors
    /// `UnknownMessage` if `q` is not open. After `Continue`, `UnknownAgent` or `TurnedOff` if the
    /// message can no longer be sent, or `PairStopped` if the user stopped the pair in Witty's views
    /// meanwhile, since only the views lift that; the message then counts as failed.
    pub fn answer(
        &mut self,
        q: QuestionId,
        a: Answer,
        now: UnixMillis,
    ) -> Result<Option<MessageId>, SendError> {
        let question = self
            .questions
            .iter()
            .find(|h| h.id == q)
            .and_then(|h| Some((h.message, self.between(h)?)));
        let Some((message, (from, to))) = question else {
            return Err(SendError::UnknownMessage);
        };
        self.questions.retain(|h| h.id != q);
        let failed = |why| Delivery::Failed(why);
        let answer = match a {
            Answer::Withdrawn => {
                self.set_state(message, failed(Undelivered::UserStopped));
                Ok(None)
            }
            Answer::Stop => {
                self.set_state(message, failed(Undelivered::UserStopped));
                self.pair_mut(from, to).stop(PairStop::Asked(from));
                Ok(None)
            }
            Answer::Continue => match self.may_continue(from, to) {
                Ok(()) => {
                    let pair = self.pair_mut(from, to);
                    (pair.count, pair.stopped) = (1, None);
                    self.set_state(message, Delivery::Waiting);
                    if let Some(i) = self.index(message) {
                        self.messages[i].at = now;
                    }
                    Ok(Some(message))
                }
                Err(e) => {
                    let why = if e == SendError::UnknownAgent {
                        Undelivered::Closed
                    } else {
                        Undelivered::UserStopped
                    };
                    self.set_state(message, failed(why));
                    Err(e)
                }
            },
        };
        self.tidy();
        answer
    }

    /// The unread messages for `p`, oldest first, now marked read.
    pub fn read(&mut self, p: PartyId) -> Vec<AgentMessage> {
        let mut out = Vec::new();
        for m in &mut self.messages {
            if m.to == p && m.state.is_unread() {
                m.state = Delivery::Read;
                self.changed.insert(m.id);
                out.push(m.clone());
            }
        }
        out
    }

    /// The user pressed a key in terminal `t`; `enter` if it was Enter. Any key holds notices there
    /// for 5 seconds. Enter also restarts the counts of the agent in `t` and lifts the stops that
    /// were answered there. While a question is open in `t`, Enter belongs to the dialog and does
    /// neither: it may be the answer No.
    pub fn user_typed(&mut self, t: TerminalId, enter: bool, now: UnixMillis) {
        self.last_keys.insert(t, now);
        if !enter {
            return;
        }
        let Some(p) = self.party_at(t).map(|p| p.id) else {
            return;
        };
        let mut asking = self.questions.iter().filter_map(|h| self.between(h));
        if asking.any(|(from, _)| from == p) {
            return;
        }
        for pair in self.pairs.values_mut().filter(|pair| pair.has(p)) {
            pair.count = 0;
            if pair.stopped == Some(PairStop::Asked(p)) {
                pair.stopped = None;
            }
        }
        self.tidy();
    }

    /// The user stops a pair, or allows it again, in Witty's own views. Such a stop is lifted only
    /// here, never by Enter. Allowing a stopped pair restarts its count; a pair that is not stopped
    /// keeps it, since only an answer continues a pair at its limit. An open question stays open.
    pub fn set_pair_stopped(&mut self, a: PartyId, b: PartyId, stopped: bool) {
        if a == b || !self.parties.contains_key(&a) || !self.parties.contains_key(&b) {
            return;
        }
        let pair = self.pair_mut(a, b);
        if stopped {
            pair.stop(PairStop::View);
        } else if pair.stopped.take().is_some() {
            pair.count = 0;
        }
        self.tidy();
    }

    /// The user discards unread message `m`; false if it is not unread. Its sender is not told.
    pub fn discard(&mut self, m: MessageId) -> bool {
        let unread = self.message(m).is_some_and(|m| m.state.is_unread());
        if unread {
            self.set_state(m, Delivery::Failed(Undelivered::Discarded));
        }
        unread
    }

    /// The messages added, changed or dropped since the last call, in id order.
    /// [`message`](Self::message) is `None` for a dropped one.
    pub fn take_changes(&mut self) -> Vec<MessageId> {
        std::mem::take(&mut self.changed).into_iter().collect()
    }

    fn index(&self, id: MessageId) -> Option<usize> {
        self.messages.binary_search_by_key(&id, |m| m.id).ok()
    }

    fn add(&mut self, m: AgentMessage) {
        self.changed.insert(m.id);
        self.messages.push(m);
    }

    fn set_state(&mut self, id: MessageId, state: Delivery) {
        if let Some(i) = self.index(id) {
            self.messages[i].state = state;
            self.changed.insert(id);
        }
    }

    fn question(&self, held: &Held) -> Option<Question> {
        let (from, to) = self.between(held)?;
        let text = self.message(held.message)?.text.clone();
        Some(Question {
            id: held.id,
            from,
            to,
            text,
        })
    }

    /// The sender and the receiver of a held message.
    fn between(&self, held: &Held) -> Option<(PartyId, PartyId)> {
        let m = self.message(held.message)?;
        match m.from {
            Sender::Agent(from) => Some((from, m.to)),
            Sender::Witty => None,
        }
    }

    fn is_asking(&self, a: PartyId, b: PartyId) -> bool {
        self.questions
            .iter()
            .filter_map(|h| self.between(h))
            .any(|(from, to)| pair::key(from, to) == pair::key(a, b))
    }

    fn pair_mut(&mut self, a: PartyId, b: PartyId) -> &mut Pair {
        self.pairs
            .entry(pair::key(a, b))
            .or_insert_with(|| Pair::new(a, b))
    }

    /// Ends the questions whose sender and receiver `which` picks, failing their messages with `why`.
    fn end_questions(&mut self, why: &Undelivered, which: impl Fn(PartyId, PartyId) -> bool) {
        let mut ended = Vec::new();
        let mut questions = std::mem::take(&mut self.questions);
        questions.retain(|h| {
            let ends = self.between(h).is_none_or(|(from, to)| which(from, to));
            if ends {
                ended.push(h.message);
            }
            !ends
        });
        self.questions = questions;
        for message in ended {
            self.set_state(message, Delivery::Failed(why.clone()));
        }
    }

    /// Of several questions about one pair, which a join can leave, keeps the oldest.
    fn end_repeated_questions(&mut self) {
        let mut asked = HashSet::new();
        let mut repeated = Vec::new();
        for h in &self.questions {
            if let Some((from, to)) = self.between(h)
                && !asked.insert(pair::key(from, to))
            {
                repeated.push(h.message);
            }
        }
        self.questions.retain(|h| !repeated.contains(&h.message));
        for message in repeated {
            self.set_state(message, Delivery::Failed(Undelivered::UserStopped));
        }
    }
}

#[cfg(test)]
mod tests;
