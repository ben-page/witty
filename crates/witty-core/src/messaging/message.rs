//! A message, how far it has come, and what a send can answer.

use std::borrow::Cow;
use std::fmt::Write as _;

use super::PartyId;
use crate::activation_token::is_format;
use crate::time::UnixMillis;

/// Defines an id shown to agents as a letter and a number, like `a12`.
macro_rules! shown_id {
    ($(#[$doc:meta])* $name:ident, $prefix:literal, $error:expr) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(u64);

        impl $name {
            /// The raw value, for adapters (wire, files) that need a plain integer.
            #[must_use]
            pub fn get(self) -> u64 {
                self.0
            }
        }

        impl From<u64> for $name {
            fn from(raw: u64) -> Self {
                Self(raw)
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, concat!($prefix, "{}"), self.0)
            }
        }

        impl std::str::FromStr for $name {
            type Err = $crate::messaging::SendError;

            /// Accepts only the exact form that is shown.
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                s.strip_prefix($prefix)
                    .filter(|d| d.bytes().all(|b| b.is_ascii_digit()) && !d.starts_with('0'))
                    .and_then(|d| d.parse().ok())
                    .map(Self)
                    .ok_or($error)
            }
        }
    };
}
pub(super) use shown_id;

shown_id!(
    /// Identifies a message; shown and parsed as `m34`.
    MessageId,
    "m",
    SendError::UnknownMessage
);

/// Identifies a question to the user. Valid only while the server runs, so it is never saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct QuestionId(u64);

impl QuestionId {
    /// The raw value, for adapters that need a plain integer.
    #[must_use]
    pub fn get(self) -> u64 {
        self.0
    }
}

impl From<u64> for QuestionId {
    fn from(raw: u64) -> Self {
        Self(raw)
    }
}

/// Who wrote a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sender {
    /// Another agent.
    Agent(PartyId),
    /// Witty itself, about a message that was not delivered.
    Witty,
}

/// How far a message has come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delivery {
    /// Held while the user is asked whether the pair may continue.
    NotSent,
    /// Unread, and its receiver has had no notice of it.
    Waiting,
    /// Unread, and its receiver has had a notice.
    Notified,
    /// Read by its receiver.
    Read,
    /// Never to be delivered.
    Failed(Undelivered),
}

impl Delivery {
    pub(super) fn is_unread(&self) -> bool {
        matches!(self, Self::Waiting | Self::Notified)
    }

    /// Read or failed: nothing more happens to it.
    pub(super) fn is_settled(&self) -> bool {
        matches!(self, Self::Read | Self::Failed(_))
    }
}

/// Why a message was not delivered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Undelivered {
    /// The receiver's terminal closed, or the sender's while the user was being asked.
    Closed,
    /// Another session started in the receiver's terminal.
    SessionChanged,
    /// The user discarded it.
    Discarded,
    /// It was held for a question, and the user decided against it: they said No, stopped the pair, or
    /// turned messages off for one of the two.
    UserStopped,
    /// It was held for a question, and one of the two agents exited before the user answered.
    AgentExited,
    /// It was held for a question that went away unanswered.
    Unanswered,
    /// The receiver could not be woken; the reason is one line of at most [`MAX_WAKE_REASON`](super::MAX_WAKE_REASON)
    /// characters.
    Wake(String),
}

/// One message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentMessage {
    /// Its id. Later messages have greater ids.
    pub id: MessageId,
    /// Who wrote it.
    pub from: Sender,
    /// Who it is for.
    pub to: PartyId,
    /// The text, at most [`MAX_MESSAGE_TEXT`](super::MAX_MESSAGE_TEXT) bytes, as the sender wrote it.
    pub text: String,
    /// When it was sent; for a message the user was asked about, when they allowed it.
    pub at: UnixMillis,
    /// The message it answers, which may have been dropped since.
    pub reply_to: Option<MessageId>,
    /// How far it has come.
    pub state: Delivery,
}

/// Whether `c` can hide text or change how the text around it reads. The two joiners stay: letters and emoji need them.
fn misleads(c: char) -> bool {
    (c.is_control() && !matches!(c, '\n' | '\t'))
        || matches!(c, '\u{2028}' | '\u{2029}')
        || (is_format(c) && !matches!(c, '\u{200c}' | '\u{200d}'))
}

/// A message's text for the user to read: its lines, without control characters and without characters that hide text or
/// turn its direction. Never longer than `raw`. The receiver still gets the text as it was sent.
#[must_use]
pub fn shown_text(raw: &str) -> Cow<'_, str> {
    if !raw.contains(misleads) {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' | '\u{2028}' | '\u{2029}' => out.push('\n'),
            c if misleads(c) => {}
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// What became of an accepted send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendOutcome {
    /// It waits for its receiver.
    Sent(MessageId),
    /// The pair is at its limit: the message is held until [`Mailbox::answer`](super::Mailbox::answer).
    Ask(Question),
}

/// A question for the user: may `from` and `to` continue?
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// Its id.
    pub id: QuestionId,
    /// The agent whose message is held. The question belongs in its terminal.
    pub from: PartyId,
    /// The message's receiver.
    pub to: PartyId,
    /// The held message's text.
    pub text: String,
}

/// The end of a [`Question`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// The user lets the pair continue.
    Continue,
    /// The user stops the pair.
    Stop,
    /// No one answered, and the dialog has gone, for this reason. The next send asks again.
    Withdrawn(Withdrawal),
}

/// Why a question ended without an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Withdrawal {
    /// One of the two agents exited, or its terminal closed.
    AgentExited,
    /// The user turned messages off for one of the two.
    TurnedOff,
    /// Anything else: its dialog was not shown or was cancelled, or the server stops.
    Unanswered,
}

impl From<Withdrawal> for Undelivered {
    fn from(why: Withdrawal) -> Self {
        match why {
            Withdrawal::AgentExited => Self::AgentExited,
            Withdrawal::TurnedOff => Self::UserStopped,
            Withdrawal::Unanswered => Self::Unanswered,
        }
    }
}

/// A refused send. The text is for the sending agent and says what to do next.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SendError {
    /// No open agent has that id or name.
    #[error("No open agent has that id or name. List the agents and use an id from the list.")]
    UnknownAgent,
    /// More than one open agent fits.
    #[error("More than one open agent matches: {}. Use one of these ids.", list(.0))]
    Ambiguous(Vec<PartyId>),
    /// Sender and receiver are the same agent.
    #[error("That is you. Choose another agent from the list.")]
    ToSelf,
    /// The text is empty or only white space.
    #[error("The message is empty. Write what the other agent needs to know.")]
    Empty,
    /// The text is over [`MAX_MESSAGE_TEXT`](super::MAX_MESSAGE_TEXT).
    #[error("The message is over 16 KiB. Write it to a file and send the file's path.")]
    TooLong,
    /// The receiver holds [`MAX_UNREAD`](super::MAX_UNREAD) unread messages.
    #[error("That agent has 20 unread messages. Wait until it has read them, then send again.")]
    MailboxFull,
    /// The user stopped this pair.
    #[error(
        "The user stopped messages between you and that agent. Don't try again until they ask you to."
    )]
    PairStopped,
    /// The user is being asked about this pair.
    #[error(
        "The user is being asked whether you and that agent may continue. Wait for their answer, then send again."
    )]
    AlreadyAsking,
    /// Messages are off for the sender or the receiver.
    #[error("Messages are turned off for you or that agent. Ask the user to turn them on.")]
    TurnedOff,
    /// There is no such message for the caller to answer, or no such question.
    #[error(
        "There is no message with that id for you to answer. Use the id of a message that another agent sent you."
    )]
    UnknownMessage,
    /// The user's Yes came after the held message had failed.
    #[error(
        "The user's answer came after the question had ended, so your message was not sent. Send it again."
    )]
    TooLate,
    /// The sender of the message being answered is not open.
    #[error("The agent that sent that message is no longer open, so your reply was not sent.")]
    SenderGone,
}

/// `a, b, c`.
pub(super) fn list(ids: &[impl std::fmt::Display]) -> String {
    let mut out = String::new();
    for id in ids {
        let comma = if out.is_empty() { "" } else { ", " };
        // Writing to a String cannot fail.
        let _ = write!(out, "{comma}{id}");
    }
    out
}
