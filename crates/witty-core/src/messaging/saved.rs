//! What outlives the server. Plain data; the file format lives in `witty-persist`.

use std::collections::HashSet;

use super::party::{Entry, Presence, clean_line, clean_name, clean_tab_name};
use super::{
    AgentMessage, AgentProcess, Delivery, MAX_MESSAGE_TEXT, MAX_WAKE_REASON, Mailbox, Pair,
    PairStop, Party, Sender, Undelivered,
};
use crate::ids::{ID_LIMIT, IdGen};
use crate::model::MAX_DISPLAY_NAME;
use crate::text::truncate_bytes;

/// A [`Mailbox`] as it is saved. Any value is safe to restore: [`Mailbox::restore`] leaves out what
/// makes no sense.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedMailbox {
    /// The agents, open or not.
    pub parties: Vec<Party>,
    /// The messages, oldest first.
    pub messages: Vec<AgentMessage>,
    /// The pairs with a count or a stop.
    pub pairs: Vec<Pair>,
    /// The greatest party id ever issued, whether or not its party is still here.
    pub last_party: u64,
    /// The greatest message id ever issued.
    pub last_message: u64,
    /// The server process whose last save this is, made for the newer server that takes over from it. That one can so
    /// tell it from an older copy. [`Mailbox::restore`] ignores it and [`Mailbox::saved`] leaves it out, so any other
    /// save removes it.
    pub handed_over_by: Option<AgentProcess>,
}

/// The greatest id taken from a file. A greater one is damage, since Witty never gets near it, and is
/// left out: issuing ids just past a damaged one near [`ID_LIMIT`] would soon give ids that the next
/// restore drops as damaged.
const MAX_SAVED_ID: u64 = ID_LIMIT / 2;

/// The greatest id seen in a file, damaged ones left out.
#[derive(Default)]
struct Last(u64);

impl Last {
    /// Notes `id`; whether a record may have it.
    fn see(&mut self, id: u64) -> bool {
        let good = (1..=MAX_SAVED_ID).contains(&id);
        if good {
            self.0 = self.0.max(id);
        }
        good
    }
}

impl Mailbox {
    /// The mailbox as `saved` left it, with every agent away until it is seen. Then call
    /// [`keep_terminals`](Self::keep_terminals).
    ///
    /// A message that was held for a question fails without stopping its pair, and the next send asks
    /// again. No dialog is remembered, even if one is still on screen: its answer is unknown, and Enter
    /// there counts as any other.
    ///
    /// Of a damaged file it drops records with an impossible or repeated id (the first one stays), and
    /// messages and pairs of agents that are missing; over-long texts and lists are cut.
    #[must_use]
    pub fn restore(saved: SavedMailbox, pause_after: u8) -> Self {
        let mut mailbox = Self::new(pause_after);
        let (mut last_party, mut last_message) = (Last::default(), Last::default());
        last_party.see(saved.last_party);
        last_message.see(saved.last_message);

        for mut party in saved.parties {
            if last_party.see(party.id.get()) {
                party.name = clean_name(&party.name);
                party.tab_name = clean_tab_name(party.tab_name.as_deref());
                party.agent_name = clean_line(&party.agent_name, MAX_DISPLAY_NAME);
                party.session_remembered &= party.session.is_some() && party.terminal.is_some();
                let presence = Presence::Away;
                mailbox
                    .parties
                    .entry(party.id)
                    .or_insert(Entry { party, presence });
            }
        }

        let mut seen = HashSet::new();
        for mut m in saved.messages {
            let from_known = match m.from {
                Sender::Witty => true,
                Sender::Agent(p) => {
                    last_party.see(p.get());
                    mailbox.parties.contains_key(&p)
                }
            };
            last_party.see(m.to.get());
            if let Some(answered) = m.reply_to {
                last_message.see(answered.get());
            }
            if last_message.see(m.id.get())
                && from_known
                && mailbox.parties.contains_key(&m.to)
                && seen.insert(m.id)
            {
                repair(&mut m);
                mailbox.messages.push(m);
            }
        }
        mailbox.messages.sort_by_key(|m| m.id);

        for mut pair in saved.pairs {
            last_party.see(pair.a.get());
            last_party.see(pair.b.get());
            if let Some(PairStop::Asked(p)) = pair.stopped {
                last_party.see(p.get());
                if !pair.has(p) {
                    // No terminal could lift it.
                    pair.stopped = Some(PairStop::View);
                }
            }
            mailbox.put_pair(pair);
        }

        mailbox.party_ids = IdGen::starting_after(last_party.0);
        mailbox.message_ids = IdGen::starting_after(last_message.0);
        mailbox.tidy();
        mailbox.changed.clear();
        mailbox
    }

    /// What to save.
    #[must_use]
    pub fn saved(&self) -> SavedMailbox {
        SavedMailbox {
            parties: self.parties.values().map(|e| e.party.clone()).collect(),
            messages: self.messages.clone(),
            pairs: self.pairs.values().copied().collect(),
            last_party: self.party_ids.passed(),
            last_message: self.message_ids.passed(),
            handed_over_by: None,
        }
    }
}

/// Brings a loaded message within what the mailbox itself would hold.
fn repair(m: &mut AgentMessage) {
    truncate_bytes(&mut m.text, MAX_MESSAGE_TEXT);
    match &mut m.state {
        Delivery::NotSent => m.state = Delivery::Failed(Undelivered::Unanswered),
        Delivery::Failed(Undelivered::Wake(why)) => *why = clean_line(why, MAX_WAKE_REASON),
        _ => {}
    }
}
