//! Upkeep after each change: the invariants, the caps, and what is dropped.

use std::collections::{BTreeMap, HashSet};

use super::party::Presence;
use super::{MAX_KEPT_MESSAGES, Mailbox, MessageId, PartyId, Sender, Undelivered};
use crate::ids::TerminalId;

/// Most agents kept only because the user turned them off or stopped a pair they are in: they are not
/// open, and no kept message names them. The ones with the fewest stops go first, being off counted as
/// one, the oldest of them before the others, and what the user decided for them goes with them.
const MAX_DEPARTED: usize = 200;

impl Mailbox {
    /// Restores the invariants after a change, and drops what is past the caps or needed no more.
    pub(super) fn tidy(&mut self) {
        // No one waits for the answer to a held message whose sender has gone.
        let open: HashSet<PartyId> = self.open_parties().map(|p| p.id).collect();
        self.fail_held(&Undelivered::UserStopped, |from, _| !open.contains(&from));
        self.join_twins();
        self.trim_dialogs();
        self.trim_messages();
        let named: HashSet<PartyId> = self
            .messages
            .iter()
            .flat_map(|m| {
                let from = match m.from {
                    Sender::Agent(p) => Some(p),
                    Sender::Witty => None,
                };
                from.into_iter().chain([m.to])
            })
            .chain(self.dialogs.iter().flat_map(|d| [d.from, d.to]))
            .collect();
        self.drop_unneeded(&named);
    }

    /// Keeps at most [`MAX_KEPT_MESSAGES`]: the oldest read or failed ones go first, then the oldest
    /// unread. The newest message and those held for a question always stay.
    fn trim_messages(&mut self) {
        let excess = self.messages.len().saturating_sub(MAX_KEPT_MESSAGES);
        if excess == 0 {
            return;
        }
        let older = &self.messages[..self.messages.len() - 1];
        let settled = older.iter().filter(|m| m.state.is_settled());
        let unread = older.iter().filter(|m| m.state.is_unread());
        let dropped: HashSet<MessageId> =
            settled.chain(unread).take(excess).map(|m| m.id).collect();
        self.messages.retain(|m| !dropped.contains(&m.id));
        self.announced_again.retain(|id| !dropped.contains(id));
        self.changed.extend(dropped);
    }

    /// Drops the parties and pairs that nothing needs. A party that is not open stays while a message
    /// or a dialog names it (`named`), while it is the last agent of its terminal, or while it could come
    /// back and is off or in a pair the user stopped.
    fn drop_unneeded(&mut self, named: &HashSet<PartyId>) {
        loop {
            let before = self.parties.len();
            let needed = self.needed(named);
            self.parties.retain(|id, _| needed.contains(id));
            self.pairs.retain(|(a, b), pair| {
                !pair.is_blank() && needed.contains(a) && needed.contains(b)
            });
            // A pair that went may have been all that kept its other party.
            if self.parties.len() == before {
                return;
            }
        }
    }

    fn needed(&self, named: &HashSet<PartyId>) -> HashSet<PartyId> {
        let taken: HashSet<TerminalId> = self.open_parties().filter_map(|p| p.terminal).collect();
        let mut needed: HashSet<PartyId> = self
            .parties
            .iter()
            .filter(|(id, e)| {
                e.presence == Presence::Open
                    || named.contains(id)
                    || e.party.terminal.is_some_and(|t| !taken.contains(&t))
            })
            .map(|(id, _)| *id)
            .collect();
        // Few stops first, then the oldest: an agent that many were kept apart from goes last, since
        // all those stops would go with it.
        let off = self.parties.values().filter(|e| !e.party.enabled);
        let mut stops: BTreeMap<PartyId, usize> = off.map(|e| (e.party.id, 1)).collect();
        for pair in self.pairs.values().filter(|p| p.stopped.is_some()) {
            for p in [pair.a, pair.b] {
                *stops.entry(p).or_default() += 1;
            }
        }
        let mut departed: Vec<(usize, PartyId)> = stops
            .into_iter()
            .filter(|(p, _)| !needed.contains(p))
            .filter(|(p, _)| self.party(*p).is_some_and(|p| p.session.is_some()))
            .map(|(p, stops)| (stops, p))
            .collect();
        departed.sort_unstable();
        needed.extend(departed.iter().rev().take(MAX_DEPARTED).map(|(_, p)| *p));
        needed
    }
}
