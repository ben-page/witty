//! Notices: when an agent is told that mail waits, and what a sender is told when mail fails.

use std::collections::{BTreeMap, BTreeSet};

use super::message::list;
use super::party::{Presence, clean_line};
use super::{
    AgentMessage, Delivery, MAX_WAKE_REASON, Mailbox, MessageId, Party, PartyId, Sender,
    Undelivered,
};
use crate::ids::TerminalId;
use crate::time::UnixMillis;

/// A notice is held until this long after the user's last key in the terminal, in milliseconds.
const KEY_HOLD_MS: u64 = 5_000;

impl Mailbox {
    /// The parties to wake now, one notice each however much is waiting. Marks their messages
    /// notified, so none is announced twice. A closed or turned-off agent gets no notice, nor does one
    /// that `can_wake` refuses: its mail stays [`Delivery::Waiting`].
    ///
    /// A notified message stays so through a restart of the server and is not announced again to the
    /// same process: that process may have had the notice and left the message unread, and must not be
    /// woken for it once more. A notice that never arrived is reported with
    /// [`notice_lost`](Self::notice_lost), in two cases: writing it to the agent's waiter failed, or a
    /// waiter reconnected. A waiter exits once it has a notice, so one that reconnects never got it. A
    /// new waiter, from the hook that runs when a turn ends (`Stop`), is not such a case.
    pub fn due_notices(
        &mut self,
        now: UnixMillis,
        can_wake: impl Fn(&Party) -> bool,
    ) -> Vec<PartyId> {
        // A key later than now means the clock was set back. Counting it as pressed now bounds the
        // hold at 5 seconds from here.
        self.last_keys.retain(|_, key| {
            *key = (*key).min(now);
            now < hold_end(*key)
        });
        let due: Vec<PartyId> = self
            .waiting_parties(can_wake)
            .filter(|(_, t)| !self.last_keys.contains_key(t))
            .map(|(p, _)| p)
            .collect();
        for m in &mut self.messages {
            if m.state == Delivery::Waiting && due.contains(&m.to) {
                m.state = Delivery::Notified;
                self.changed.insert(m.id);
            }
        }
        due
    }

    /// When [`due_notices`](Self::due_notices) next has something for the parties `can_wake` accepts, if
    /// anything waits for them; a moment in the past means now. Call `due_notices` first: it corrects
    /// the holds after the clock was set back.
    #[must_use]
    pub fn next_due(&self, can_wake: impl Fn(&Party) -> bool) -> Option<UnixMillis> {
        self.waiting_parties(can_wake)
            .map(|(_, t)| {
                self.last_keys
                    .get(&t)
                    .copied()
                    .map_or(UnixMillis(0), hold_end)
            })
            .min()
    }

    /// The parties that a notice would reach and that have a message not announced yet.
    fn waiting_parties(
        &self,
        can_wake: impl Fn(&Party) -> bool,
    ) -> impl Iterator<Item = (PartyId, TerminalId)> {
        let waiting: BTreeSet<PartyId> = self
            .messages
            .iter()
            .filter(|m| m.state == Delivery::Waiting)
            .map(|m| m.to)
            .collect();
        waiting.into_iter().filter_map(move |p| {
            let party = self.party(p).filter(|p| p.enabled && can_wake(p))?;
            Some((p, party.terminal.filter(|_| self.is_open(p))?))
        })
    }

    /// The last notice for `p` never reached it ([`due_notices`](Self::due_notices) says when that is
    /// so): what it announced waits for a notice again. Does nothing if `p` is not open.
    pub fn notice_lost(&mut self, p: PartyId) {
        if self.is_open(p) {
            self.announce_again(p);
        }
    }

    /// Waking `p` for the messages `announced` failed for good: those it has not read fail, and their senders are told.
    /// Others that it had a notice of stay, for that notice may have arrived.
    pub fn wake_failed(&mut self, p: PartyId, announced: &[MessageId], why: &str, now: UnixMillis) {
        let why = Undelivered::Wake(clean_line(why, MAX_WAKE_REASON));
        self.fail_mail(p, &why, now, |m| {
            m.state == Delivery::Notified && announced.contains(&m.id)
        });
        self.tidy();
    }

    /// Fails the messages to `p` that `which` picks, and tells each sender once.
    pub(super) fn fail_mail(
        &mut self,
        p: PartyId,
        why: &Undelivered,
        now: UnixMillis,
        which: impl Fn(&AgentMessage) -> bool,
    ) {
        let mut by_sender: BTreeMap<PartyId, Vec<MessageId>> = BTreeMap::new();
        for m in &mut self.messages {
            if m.to == p && which(m) {
                m.state = Delivery::Failed(why.clone());
                self.changed.insert(m.id);
                if let Sender::Agent(from) = m.from {
                    by_sender.entry(from).or_default().push(m.id);
                }
            }
        }
        for (sender, failed) in by_sender {
            let may_read = self
                .parties
                .get(&sender)
                .is_some_and(|e| e.presence != Presence::Closed);
            if may_read && sender != p {
                let id = self.message_ids.next();
                self.add(AgentMessage {
                    id,
                    from: Sender::Witty,
                    to: sender,
                    text: failure_text(&failed, p, why),
                    at: now,
                    reply_to: None,
                    state: Delivery::Waiting,
                });
            }
        }
    }
}

/// When a key pressed at `key` stops holding notices.
fn hold_end(key: UnixMillis) -> UnixMillis {
    UnixMillis(key.0.saturating_add(KEY_HOLD_MS))
}

/// What Witty tells a sender. It holds ids only: a name or a vendor's error is text that others
/// wrote, and here it would read as Witty's own words.
fn failure_text(failed: &[MessageId], to: PartyId, why: &Undelivered) -> String {
    let (noun, verb) = if failed.len() == 1 {
        ("message", "was")
    } else {
        ("messages", "were")
    };
    let why = match why {
        Undelivered::Closed => "its terminal closed",
        Undelivered::SessionChanged => "another session started in its terminal",
        Undelivered::Discarded => "the user discarded it",
        Undelivered::UserStopped => "the user stopped it",
        Undelivered::AgentExited => "one of the two agents exited",
        Undelivered::Unanswered => "nobody answered whether you may go on",
        Undelivered::Wake(_) => "Witty could not wake it",
    };
    format!(
        "Your {noun} {} to agent {to} {verb} not delivered: {why}.",
        list(failed)
    )
}
