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

use std::collections::{BTreeMap, BTreeSet};

use crate::ids::{IdGen, TerminalId};
use crate::time::UnixMillis;

mod dialog;
mod follow;
mod message;
mod notice;
mod pair;
mod party;
mod saved;
mod upkeep;

pub use message::{
    AgentMessage, Answer, Delivery, MessageId, Question, QuestionId, SendError, SendOutcome,
    Sender, Undelivered, Withdrawal, shown_text,
};
pub use pair::{Pair, PairStop};
pub use party::{AgentProcess, Party, PartyId, SeenAgent, clean_name};
pub use saved::SavedMailbox;

use dialog::Dialog;
use party::{Entry, Presence};

/// Messages a pair of agents exchanges before the user is asked, unless a setting says otherwise.
pub const DEFAULT_PAUSE_AFTER: u8 = 6;
/// Longest message text, in bytes.
pub const MAX_MESSAGE_TEXT: usize = 16 * 1024;
/// Most unread messages one agent holds from other agents.
pub const MAX_UNREAD: usize = 20;
/// Most messages kept, whatever their state.
pub const MAX_KEPT_MESSAGES: usize = 500;
/// Longest reason kept for a failed wake, in characters.
pub const MAX_WAKE_REASON: usize = 256;

/// Every message, the agents they are between, and what the user allowed.
///
/// Invariants, between calls: the parties of every message and pair are known, and `messages` is in id
/// order. A [`Delivery::NotSent`] message has one dialog, its sender is open, and a pair has at most one
/// such message. The parties of every dialog are known. A party that is not open never has the session
/// of exactly one that is.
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
    /// Oldest first.
    dialogs: Vec<Dialog>,
    /// The user's last key in each terminal, while it can still hold a notice.
    last_keys: BTreeMap<TerminalId, UnixMillis>,
    changed: BTreeSet<MessageId>,
    /// The kept messages that were announced again after a lost reading. Not saved.
    announced_again: BTreeSet<MessageId>,
    /// The agents seen since every pair was made to ask first ([`ask_every_pair`](Self::ask_every_pair)), each of
    /// which has a count with the others. Not saved, but the counts are.
    asks_first: Option<BTreeSet<PartyId>>,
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
            dialogs: Vec::new(),
            last_keys: BTreeMap::new(),
            changed: BTreeSet::new(),
            announced_again: BTreeSet::new(),
            asks_first: None,
        }
    }

    /// Changes the limit. Counts stay, so it applies from the next message on.
    pub fn set_pause_after(&mut self, n: u8) {
        self.pause_after = n;
    }

    /// Has every pair ask the user before its next message, whatever the limit is or becomes: for a mailbox restored
    /// from an older copy than the last, which can lack a No that the user gave since. Call it after
    /// [`restore`](Self::restore), before anything is seen.
    ///
    /// The older the copy, the more agents and pairs it does not know, so any two agents seen from here on ask once,
    /// also two that start much later. An answer or Enter settles it as at the limit.
    pub fn ask_every_pair(&mut self) {
        for pair in self.pairs.values_mut() {
            pair.ask_first();
        }
        self.asks_first = Some(BTreeSet::new());
    }

    /// Agent `p` is seen: with each one seen before it asks the user first, if [`ask_every_pair`](Self::ask_every_pair)
    /// said so.
    fn ask_first(&mut self, p: PartyId) {
        let Some(seen) = &mut self.asks_first else {
            return;
        };
        let before: Vec<PartyId> = seen.iter().copied().collect();
        if !seen.insert(p) {
            return;
        }
        for q in before {
            // One that is not kept any more goes again with the next upkeep.
            self.pair_mut(p, q).ask_first();
        }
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

    /// Sends `text` from one open agent to another.
    ///
    /// # Errors
    /// Any [`SendError`] but `Ambiguous`, `UnknownMessage`, `TooLate` and `SenderGone`. Nothing is kept
    /// of a refused message.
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
        let Some((terminal, process)) = self
            .party(from)
            .and_then(|p| Some((p.terminal?, p.process)))
        else {
            return Err(SendError::UnknownAgent);
        };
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
            self.dialogs.push(Dialog {
                id,
                message,
                from,
                to,
                terminal,
                process,
            });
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

    /// Ends question `q`: call it once for each, with `Withdrawn` when its dialog went away unanswered.
    /// `Continue` sends the held message, returns its id and starts the pair's count again with it. The
    /// other answers send nothing and return `None`.
    ///
    /// The held message can fail before the answer comes, when its sender was not seen for a moment or
    /// was joined to another agent. `Stop` still stops the pair then.
    ///
    /// # Errors
    /// `UnknownMessage` if `q` was answered, or its dialog went with its process or its terminal.
    /// `TooLate` for `Continue` if the held message has failed: nothing is sent, and the next send asks
    /// again. After `Continue`, `UnknownAgent` or `TurnedOff` if the message can no longer be sent, or
    /// `PairStopped` if the user stopped the pair in Witty's views meanwhile, since only the views lift
    /// that; the message then counts as failed.
    pub fn answer(
        &mut self,
        q: QuestionId,
        a: Answer,
        now: UnixMillis,
    ) -> Result<Option<MessageId>, SendError> {
        let Some(i) = self.dialogs.iter().position(|d| d.id == q) else {
            return Err(SendError::UnknownMessage);
        };
        let dialog = self.dialogs.remove(i);
        let held = self.is_held(&dialog);
        let Dialog {
            message, from, to, ..
        } = dialog;
        let failed = |why| Delivery::Failed(why);
        match a {
            Answer::Stop if held => self.set_state(message, failed(Undelivered::UserStopped)),
            Answer::Withdrawn(why) if held => self.set_state(message, failed(why.into())),
            _ => {}
        }
        let answer = match a {
            Answer::Withdrawn(_) => Ok(None),
            Answer::Stop => {
                // They can have become one agent since.
                if from != to {
                    self.pair_mut(from, to).stop(PairStop::Asked(from));
                }
                Ok(None)
            }
            Answer::Continue if !held => Err(SendError::TooLate),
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

    /// The unread messages for `p`, oldest first.
    pub fn unread(&self, p: PartyId) -> impl Iterator<Item = &AgentMessage> {
        let messages = self.messages.iter();
        messages.filter(move |m| m.to == p && m.state.is_unread())
    }

    /// The unread messages for `p`, oldest first, now marked read.
    pub fn read(&mut self, p: PartyId) -> Vec<AgentMessage> {
        let ids: Vec<MessageId> = self.unread(p).map(|m| m.id).collect();
        self.mark_read(&ids);
        ids.iter()
            .filter_map(|id| self.message(*id).cloned())
            .collect()
    }

    /// Marks the messages `ids` read, of those that are unread.
    pub fn mark_read(&mut self, ids: &[MessageId]) {
        for &id in ids {
            if self.message(id).is_some_and(|m| m.state.is_unread()) {
                self.set_state(id, Delivery::Read);
            }
        }
    }

    /// The reply that carried the messages `ids`, read just now, never reached their reader: they are unread again.
    /// Only those that still count as read change. For a receiver whose terminal has closed since they fail, as its
    /// unread mail did then, and their senders are told.
    ///
    /// A message waits for a notice again after its first lost reading only. After another it is
    /// [`Delivery::Notified`]: a notice can start a turn of the agent, and one whose readings are always lost would be
    /// woken without end. A restart of the server forgets this, so it allows one more.
    ///
    /// Call it once for each such reply. More than [`MAX_UNREAD`] can be unread after it, which only stops new ones.
    pub fn read_lost(&mut self, ids: &[MessageId], now: UnixMillis) {
        let mut closed = BTreeSet::new();
        let mut changed = false;
        for &id in ids {
            let Some(i) = self.index(id) else {
                continue;
            };
            if self.messages[i].state != Delivery::Read {
                continue;
            }
            changed = true;
            let state = if self.announced_again.insert(id) {
                Delivery::Waiting
            } else {
                Delivery::Notified
            };
            self.set_state(id, state);
            let to = self.messages[i].to;
            if self
                .parties
                .get(&to)
                .is_some_and(|e| e.presence == Presence::Closed)
            {
                closed.insert(to);
            }
        }
        for p in closed {
            self.fail_mail(p, &Undelivered::Closed, now, |m| m.state.is_unread());
        }
        if changed {
            self.tidy();
        }
    }

    /// The user pressed a key in terminal `t`; `enter` if it was Enter. Any key holds notices there
    /// for 5 seconds. Enter also restarts the counts of the agent in `t` and lifts the stops that
    /// were answered there. While a dialog may be on screen in `t`, Enter belongs to it and does
    /// neither: it may be the answer No. That lasts until [`answer`](Self::answer), whether or not the
    /// dialog's message is still held.
    ///
    /// Returns whether [`saved`](Self::saved) changed. Most keys change nothing there.
    pub fn user_typed(&mut self, t: TerminalId, enter: bool, now: UnixMillis) -> bool {
        self.last_keys.insert(t, now);
        if !enter || self.dialogs.iter().any(|d| d.terminal == t) {
            return false;
        }
        let Some(p) = self.party_at(t).map(|p| p.id) else {
            return false;
        };
        let mut changed = false;
        for pair in self.pairs.values_mut().filter(|pair| pair.has(p)) {
            let lifts = pair.stopped == Some(PairStop::Asked(p));
            changed |= lifts || pair.count > 0;
            pair.count = 0;
            if lifts {
                pair.stopped = None;
            }
        }
        if changed {
            self.tidy();
        }
        changed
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

    fn pair_mut(&mut self, a: PartyId, b: PartyId) -> &mut Pair {
        self.pairs
            .entry(pair::key(a, b))
            .or_insert_with(|| Pair::new(a, b))
    }
}

#[cfg(test)]
mod tests;
