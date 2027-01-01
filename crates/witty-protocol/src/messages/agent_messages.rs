//! What windows see of the messages agents exchange: the messages, who wrote them, the pairs the user stopped or is
//! asked about, and which kinds of agent take part.

use crate::{MAX_AGENT_ID, TerminalId, WireName, WireText};
use serde::{Deserialize, Serialize};

/// Longest message between agents, in bytes: the most the server accepts.
pub const MAX_MESSAGE_TEXT: usize = witty_core::messaging::MAX_MESSAGE_TEXT;
/// Most messages between agents the server keeps, and so the most one feed names.
pub const MAX_AGENT_MESSAGES: usize = witty_core::messaging::MAX_KEPT_MESSAGES;
/// Most messages in one [`ServerMsg::AgentMessages`](crate::ServerMsg::AgentMessages). With every text at its cap that
/// is under 1 MiB, so one part never holds up a window's other messages for long.
pub const MAX_MESSAGES_PART: usize = 32;
/// Most pairs in one [`ServerMsg::AgentMessages`](crate::ServerMsg::AgentMessages).
pub const MAX_AGENT_PAIRS: usize = 500;
/// Most kinds of agent in one [`ServerMsg::AgentMessages`](crate::ServerMsg::AgentMessages).
pub const MAX_AGENT_KINDS: usize = 16;
/// Longest command in [`MessagesStateView::NeedsRestart`], in bytes.
pub const MAX_RESTART_COMMAND: usize = 1024;
/// Longest reason in [`MessagesStateView::NotYet`], in bytes.
pub const MAX_NOT_YET: usize = 256;

/// One message between two agents, or from Witty to an agent.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct AgentMessageView {
    /// Its id. Later messages have greater ids.
    pub id: u64,
    /// Who wrote it.
    pub from: PartyView,
    /// Who it is for.
    pub to: PartyView,
    /// The text (at most 16 KiB). An agent wrote it: it can have several lines, but holds no other control characters
    /// and nothing invisible that changes how it reads.
    pub text: WireText<MAX_MESSAGE_TEXT>,
    /// When it was sent, in milliseconds since the Unix epoch.
    pub at_unix_ms: u64,
    /// How far it has come.
    pub state: DeliveryView,
}

/// One side of a message. Names are one line, without control or invisible characters; agents choose their own, so two
/// can have the same.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct PartyView {
    /// Its id; 0 is Witty itself.
    pub id: u64,
    /// The name of its work, as other agents see it (at most 256 chars).
    pub name: WireName,
    /// The agent program's name (at most 256 chars); empty for Witty.
    pub agent: WireName,
    /// The terminal it runs in, or ran in last; `None` once that closed or went to another session.
    pub term: Option<TerminalId>,
}

/// How far a message has come.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub enum DeliveryView {
    /// Held while the user is asked whether the two agents may go on.
    NotSent,
    /// Unread, and its receiver was not told of it yet.
    #[default]
    Waiting,
    /// Unread, and its receiver was told.
    Notified,
    /// Read.
    Read,
    /// It will not be delivered.
    Failed(UndeliveredView),
}

/// Why a message was not delivered.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub enum UndeliveredView {
    /// The receiver's terminal closed, or the sender's while the user was asked.
    #[default]
    Closed,
    /// Another session started in the receiver's terminal.
    SessionChanged,
    /// The user discarded it.
    Discarded,
    /// The user was asked, and did not let the two agents go on.
    NotAllowed,
    /// The receiver could not be woken.
    NotWoken {
        /// Why, in one line (at most 256 chars).
        why: WireName,
    },
    /// The user was asked, and one of the two agents exited before the answer.
    AgentExited,
    /// The user was to be asked, and the question ended without an answer.
    Unanswered,
}

/// Two agents the user stopped or is asked about.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PairView {
    /// The party with the smaller id.
    pub a: u64,
    /// The party with the greater id.
    pub b: u64,
    /// The user stopped them.
    pub stopped: bool,
    /// The terminal in which the user is asked whether they may go on.
    pub asking: Option<TerminalId>,
    /// How many messages they exchanged without the user, if that is why the user is asked. `None` while nobody is
    /// asked, and when the user is asked because an earlier answer may be lost.
    pub without_user: Option<u32>,
}

/// One kind of agent that can exchange messages.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct KindView {
    /// Adapter id (at most 64 bytes).
    pub adapter: WireText<MAX_AGENT_ID>,
    /// Display name of the agent (at most 256 chars).
    pub name: WireName,
    /// Whether the user turned messages on for it.
    pub on: bool,
    /// What is being done about that. A wish for the other waits until it is done.
    pub change: Option<KindChangeView>,
}

/// What is being done to the configuration of one kind of agent.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum KindChangeView {
    /// Messages are being turned on. They are not on yet.
    TurningOn,
    /// What they needed is being removed. They are off already.
    TurningOff,
}

/// Messages in one terminal's agent.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct MessagesView {
    /// The kept messages it wrote or received.
    pub count: u32,
    /// Whether it takes part.
    pub state: MessagesStateView,
    /// The other agent (at most 256 chars), while the user is asked in this terminal whether the two may go on. The
    /// terminal then needs the user, whatever its status ([`needs_user`](crate::needs_user)).
    pub asking: Option<WireName>,
    /// Which question `asking` is, 0 without one: another number is another question, also about the same agent. It
    /// stays while the agent is out of view. The numbers start again with the server.
    pub question: u64,
}

/// Whether the agent in a terminal exchanges messages.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub enum MessagesStateView {
    /// Messages are off for its kind.
    #[default]
    Off,
    /// It exchanges messages.
    On,
    /// The user turned it off in this terminal.
    TurnedOff,
    /// It started before messages were turned on for its kind.
    NeedsRestart {
        /// The command that resumes its session (at most 1 KiB).
        command: WireText<MAX_RESTART_COMMAND>,
        /// It has to run in another tab: closing the agent ends its terminal.
        other_tab: bool,
    },
    /// It cannot take part yet.
    NotYet {
        /// Why, in one line (at most 256 bytes).
        why: WireText<MAX_NOT_YET>,
    },
}

/// What a terminal shows while the user is asked whether its agent may go on exchanging messages with `other`.
#[must_use]
pub fn asks_line(other: &str) -> String {
    format!("Asks: keep messaging {other}?")
}
