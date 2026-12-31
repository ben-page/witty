//! What this window knows of the messages agents exchange: the feed the server sends while the window is subscribed
//! ([`MessageFeed`]), the words for how far a message has come ([`state_text`]) and which page an activity panel shows
//! ([`PanelPage`]).
//!
//! `tests` tests the feed and the words.

use std::collections::{BTreeMap, HashMap, HashSet};

use witty_protocol::{
    AgentMessageView, DeliveryView, KindView, PairView, PartyView, ServerMsg, TerminalId,
    UndeliveredView,
};

/// The party id of Witty itself, which writes to agents and runs in no terminal.
pub(crate) const WITTY: u64 = 0;

/// A page of an agent's activity panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PanelPage {
    /// The commands it ran.
    #[default]
    Commands,
    /// The messages it wrote and received.
    Messages,
}

impl PanelPage {
    /// The pages' names, in the order the panel's switch shows them.
    pub(crate) const NAMES: [&'static str; 2] = ["Commands", "Messages"];

    /// This page's index in [`Self::NAMES`].
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Commands => 0,
            Self::Messages => 1,
        }
    }

    /// The page at `index` of [`Self::NAMES`].
    pub(crate) fn at(index: usize) -> Self {
        if index == 0 {
            Self::Commands
        } else {
            Self::Messages
        }
    }
}

/// Two agents that exchanged messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "a page of all conversations reads them")
)]
pub(crate) struct Conversation<'a> {
    /// The party with the smaller id.
    pub(crate) a: &'a PartyView,
    /// The party with the greater id.
    pub(crate) b: &'a PartyView,
    /// Their newest message.
    pub(crate) last: &'a AgentMessageView,
}

/// The messages between agents, as the server last told them. Empty until a subscription's first part arrives.
#[derive(Debug, Default)]
pub(crate) struct MessageFeed {
    /// By id, so oldest first.
    messages: BTreeMap<u64, AgentMessageView>,
    /// The newest view of each party a message names. Every message holds the same one.
    parties: HashMap<u64, PartyView>,
    pairs: Vec<PairView>,
    kinds: Vec<KindView>,
    /// The first part has arrived.
    loaded: bool,
    generation: u64,
    revision: u64,
}

impl MessageFeed {
    /// Takes an [`ServerMsg::AgentMessages`]; other messages change nothing. Until a first part (`reset`) arrives, the
    /// others are of a subscription that ended.
    pub(crate) fn apply(&mut self, msg: &ServerMsg) {
        let ServerMsg::AgentMessages {
            reset,
            messages,
            dropped,
            pairs,
            kinds,
        } = msg
        else {
            return;
        };
        if *reset {
            self.clear();
            self.loaded = true;
        } else if !self.loaded {
            return;
        }
        self.revision += 1;
        for m in messages {
            self.meet(&m.from);
            self.meet(&m.to);
            self.messages.insert(m.id, m.clone());
        }
        for id in dropped {
            self.messages.remove(id);
        }
        if !dropped.is_empty() {
            let named = |id| self.messages.values().any(|m| is_of(m, id));
            self.parties.retain(|&id, _| named(id));
        }
        self.pairs.clear();
        self.pairs.extend_from_slice(pairs);
        self.kinds.clear();
        self.kinds.extend_from_slice(kinds);
    }

    /// Takes `party` as the newest view of itself, for every message that names it.
    fn meet(&mut self, party: &PartyView) {
        match self.parties.insert(party.id, party.clone()) {
            Some(old) if old != *party => {
                for m in self.messages.values_mut() {
                    for side in [&mut m.from, &mut m.to] {
                        if side.id == party.id {
                            side.clone_from(party);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Forgets everything, until the next first part.
    pub(crate) fn clear(&mut self) {
        *self = Self {
            generation: self.generation + 1,
            revision: self.revision + 1,
            ..Self::default()
        };
    }

    /// Whether the first part has arrived.
    pub(crate) fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// Another number after each reset: what a view kept of a message's text is void then. Within one, a message's text
    /// never changes.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Another number after each change.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// Message `id`.
    pub(crate) fn message(&self, id: u64) -> Option<&AgentMessageView> {
        self.messages.get(&id)
    }

    /// The newest view of party `id`.
    pub(crate) fn party(&self, id: u64) -> Option<&PartyView> {
        self.parties.get(&id)
    }

    /// The messages the agent in `term` wrote or received, oldest first.
    pub(crate) fn of_terminal(
        &self,
        term: TerminalId,
    ) -> impl Iterator<Item = &AgentMessageView> + Clone {
        let here = move |p: &PartyView| p.term == Some(term);
        self.messages
            .values()
            .filter(move |m| here(&m.from) || here(&m.to))
    }

    /// Every two agents that exchanged messages, the pair with the newest message first.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a page of all conversations reads them")
    )]
    pub(crate) fn conversations(&self) -> Vec<Conversation<'_>> {
        let mut seen = HashSet::new();
        self.messages
            .values()
            .rev()
            .filter_map(|last| {
                let (a, b) = if last.from.id <= last.to.id {
                    (&last.from, &last.to)
                } else {
                    (&last.to, &last.from)
                };
                seen.insert((a.id, b.id))
                    .then_some(Conversation { a, b, last })
            })
            .collect()
    }

    /// The messages between parties `a` and `b`, both ways, oldest first.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a page of all conversations reads them")
    )]
    pub(crate) fn conversation(
        &self,
        a: u64,
        b: u64,
    ) -> impl Iterator<Item = &AgentMessageView> + Clone {
        self.messages.values().filter(move |m| {
            let ends = (m.from.id, m.to.id);
            ends == (a, b) || ends == (b, a)
        })
    }

    /// What is known of parties `a` and `b`, in either order, while the user stopped them or is asked about them.
    pub(crate) fn pair(&self, a: u64, b: u64) -> Option<&PairView> {
        let ends = (a.min(b), a.max(b));
        self.pairs.iter().find(|p| (p.a, p.b) == ends)
    }

    /// The kinds of agent that can exchange messages.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a page of all conversations reads them")
    )]
    pub(crate) fn kinds(&self) -> &[KindView] {
        &self.kinds
    }
}

/// Whether party `id` wrote or received `m`.
fn is_of(m: &AgentMessageView, id: u64) -> bool {
    m.from.id == id || m.to.id == id
}

/// How far a message has come, in words: what they start with, and the receiver's own reason after them (empty but for
/// a receiver that could not be woken).
pub(crate) fn state_words(state: &DeliveryView) -> (&'static str, &str) {
    let words = match state {
        DeliveryView::NotSent => "Not sent yet",
        DeliveryView::Waiting => "Waiting",
        DeliveryView::Notified => "Notified",
        DeliveryView::Read => "Read",
        DeliveryView::Failed(why) => match why {
            UndeliveredView::Closed => "Not delivered: the terminal closed",
            UndeliveredView::SessionChanged => "Not delivered: another session started there",
            UndeliveredView::Discarded => "Not delivered: discarded",
            UndeliveredView::NotAllowed => {
                "Not delivered: the two agents were not allowed to go on"
            }
            UndeliveredView::NotWoken { why } => return ("Not delivered: ", why),
        },
    };
    (words, "")
}

/// How far a message has come ([`state_words`] together).
pub(crate) fn state_text(state: &DeliveryView) -> String {
    let (words, why) = state_words(state);
    format!("{words}{why}")
}

/// Whether a message is on its way and unread, so the user can still discard it.
pub(crate) fn is_unread(state: &DeliveryView) -> bool {
    match state {
        DeliveryView::Waiting | DeliveryView::Notified => true,
        DeliveryView::NotSent | DeliveryView::Read | DeliveryView::Failed(_) => false,
    }
}

#[cfg(test)]
mod tests;
