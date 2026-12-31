//! The dialogs that ask the user whether a pair may continue.
//!
//! A dialog and the message it is about end separately. The message fails as soon as its sender is no
//! longer seen, but the dialog can stay on screen, and an answer or an Enter there is still about it.
//!
//! A dialog is forgotten when it is answered, when another process is seen in its terminal, when its
//! session is seen in another process, and when its terminal closes. Until then their number is
//! bounded: one per pair whose message is held, and `MAX_LATE_DIALOGS` per terminal after that.

use std::collections::{BTreeMap, HashSet};

use super::{
    AgentProcess, Delivery, Mailbox, MessageId, PartyId, Question, QuestionId, Undelivered, pair,
};
use crate::ids::TerminalId;

/// Most dialogs remembered in one terminal after their message has failed; the oldest go first. An
/// answer to a forgotten one is unknown, but Enter stays guarded by those that are left.
const MAX_LATE_DIALOGS: usize = 20;

/// A dialog that may be on screen. It is open while its message is held ([`Delivery::NotSent`]), and
/// late once that has failed.
#[derive(Debug)]
pub(super) struct Dialog {
    pub(super) id: QuestionId,
    pub(super) message: MessageId,
    /// The agent that shows it.
    pub(super) from: PartyId,
    pub(super) to: PartyId,
    pub(super) terminal: TerminalId,
    /// The process that shows it, once known.
    pub(super) process: Option<AgentProcess>,
}

impl Mailbox {
    /// The questions the user has not answered yet and whose message is still held.
    pub fn questions(&self) -> impl Iterator<Item = Question> {
        self.dialogs
            .iter()
            .filter(|d| self.is_held(d))
            .filter_map(|d| {
                Some(Question {
                    id: d.id,
                    from: d.from,
                    to: d.to,
                    text: self.message(d.message)?.text.clone(),
                })
            })
    }

    /// The two agents that question `q` is about, sender first, until its dialog is forgotten: also when its message has
    /// failed since. Ask for them when they are needed, as an agent that is joined to another changes its id.
    #[must_use]
    pub fn asked_about(&self, q: QuestionId) -> Option<(PartyId, PartyId)> {
        let dialog = self.dialogs.iter().find(|d| d.id == q)?;
        Some((dialog.from, dialog.to))
    }

    pub(super) fn is_held(&self, d: &Dialog) -> bool {
        self.message(d.message)
            .is_some_and(|m| m.state == Delivery::NotSent)
    }

    /// Whether a message between the two is held for the user's answer.
    pub(super) fn is_asking(&self, a: PartyId, b: PartyId) -> bool {
        self.dialogs
            .iter()
            .any(|d| pair::key(d.from, d.to) == pair::key(a, b) && self.is_held(d))
    }

    /// Fails the held messages whose sender and receiver `which` picks. Their dialogs stay.
    pub(super) fn fail_held(
        &mut self,
        why: &Undelivered,
        which: impl Fn(PartyId, PartyId) -> bool,
    ) {
        let failed: Vec<MessageId> = self
            .dialogs
            .iter()
            .filter(|d| which(d.from, d.to) && self.is_held(d))
            .map(|d| d.message)
            .collect();
        for message in failed {
            self.set_state(message, Delivery::Failed(why.clone()));
        }
    }

    /// Of several messages held for one pair, which a join can leave, keeps the oldest.
    pub(super) fn fail_repeated(&mut self) {
        let mut asked = HashSet::new();
        let repeated: Vec<MessageId> = self
            .dialogs
            .iter()
            .filter(|d| self.is_held(d) && !asked.insert(pair::key(d.from, d.to)))
            .map(|d| d.message)
            .collect();
        for message in repeated {
            self.set_state(message, Delivery::Failed(Undelivered::UserStopped));
        }
    }

    /// Forgets the dialogs that `gone` picks: their process or terminal has ended.
    pub(super) fn close_dialogs(&mut self, gone: impl Fn(&Dialog) -> bool) {
        let (closed, open): (Vec<Dialog>, Vec<Dialog>) = std::mem::take(&mut self.dialogs)
            .into_iter()
            .partition(gone);
        self.dialogs = open;
        for d in closed {
            if self.is_held(&d) {
                self.set_state(d.message, Delivery::Failed(Undelivered::UserStopped));
            }
        }
    }

    /// Party `p` is the agent in terminal `t`, in `process` if known. A dialog of another process there
    /// has gone; one of the same process is `p`'s, whoever it was before.
    pub(super) fn claim_dialogs(
        &mut self,
        t: TerminalId,
        p: PartyId,
        process: Option<AgentProcess>,
    ) {
        if process.is_none() {
            return;
        }
        self.close_dialogs(|d| d.terminal == t && d.process.is_some() && d.process != process);
        for d in self.dialogs.iter_mut().filter(|d| d.terminal == t) {
            if d.process.is_some() {
                d.from = p;
            } else if d.from == p {
                d.process = process;
            }
        }
    }

    /// Forgets the oldest late dialogs of a terminal that has too many.
    pub(super) fn trim_dialogs(&mut self) {
        let mut late: BTreeMap<TerminalId, usize> = BTreeMap::new();
        let mut forgotten = HashSet::new();
        for d in self.dialogs.iter().rev().filter(|d| !self.is_held(d)) {
            let count = late.entry(d.terminal).or_default();
            *count += 1;
            if *count > MAX_LATE_DIALOGS {
                forgotten.insert(d.id);
            }
        }
        self.dialogs.retain(|d| !forgotten.contains(&d.id));
    }
}
