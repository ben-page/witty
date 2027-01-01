//! Messages between agents, as windows see them.

use witty_core::messaging::{
    AgentMessage, Delivery, MAX_WAKE_REASON, Mailbox, Party, Sender, Undelivered, shown_text,
};

use crate::{
    AgentMessageView, DeliveryView, MAX_TITLE, PartyView, UndeliveredView, WireName, WireText,
};

// A reason core keeps always fits the wire's name.
const _: () = assert!(MAX_WAKE_REASON <= MAX_TITLE);

/// The name of party 0, which stands for messages about messages.
const WITTY: &str = "Witty";

/// An agent that exchanges messages, on the wire. Core has already made its names one line without control or
/// direction characters.
#[must_use]
pub fn party_view(p: &Party) -> PartyView {
    PartyView {
        id: p.id.get(),
        name: WireName::cut(p.name.as_str()),
        agent: WireName::cut(p.agent_name.as_str()),
        term: p.terminal.map(Into::into),
    }
}

/// Message `m` of `mailbox` on the wire, its text cleaned for a reader ([`shown_text`]).
#[must_use]
pub fn message_view(mailbox: &Mailbox, m: &AgentMessage) -> AgentMessageView {
    let party = |id| {
        mailbox.party(id).map_or_else(
            || PartyView {
                id: id.get(),
                ..PartyView::default()
            },
            party_view,
        )
    };
    AgentMessageView {
        id: m.id.get(),
        from: match m.from {
            Sender::Agent(id) => party(id),
            Sender::Witty => PartyView {
                name: WireName::cut(WITTY),
                ..PartyView::default()
            },
        },
        to: party(m.to),
        text: WireText::cut(shown_text(&m.text)),
        at_unix_ms: m.at.0,
        state: DeliveryView::from(&m.state),
    }
}

impl From<&Delivery> for DeliveryView {
    fn from(d: &Delivery) -> Self {
        match d {
            Delivery::NotSent => Self::NotSent,
            Delivery::Waiting => Self::Waiting,
            Delivery::Notified => Self::Notified,
            Delivery::Read => Self::Read,
            Delivery::Failed(why) => Self::Failed(why.into()),
        }
    }
}

impl From<&Undelivered> for UndeliveredView {
    fn from(why: &Undelivered) -> Self {
        match why {
            Undelivered::Closed => Self::Closed,
            Undelivered::SessionChanged => Self::SessionChanged,
            Undelivered::Discarded => Self::Discarded,
            Undelivered::UserStopped => Self::NotAllowed,
            Undelivered::AgentExited => Self::AgentExited,
            Undelivered::Unanswered => Self::Unanswered,
            Undelivered::Wake(why) => Self::NotWoken {
                why: WireName::cut(why.as_str()),
            },
        }
    }
}
