//! What the control socket's peers are told: refusals, agents and messages as rows, and the question. No text here
//! holds a message's, but the rows of a read.

use witty_agents::{AgentRow, ControlReply, MessageRow, NOT_SHOWN};
use witty_core::messaging::{AgentMessage, Delivery, Mailbox, Party, SendError, Sender};
use witty_core::{Status, UnixMillis};

use super::feed::Restart;

/// Why an agent that is told by its session is not told yet.
pub(super) const NO_SESSION_YET: &str = "Witty can't tell which session this is. It may be new, or its name is long or not \
                                         unique. Messages wait until it can; /rename to a short, unique name helps.";

/// Why no agent can read or send.
pub(super) const NO_SOCKET: &str = "Witty can't take requests from agents now, because its socket for them did not open. It \
                                    keeps trying; server.log says why.";

/// Why an agent that is told by a waiter of its own is not told now, though it does nothing.
pub(super) const NO_WAITER: &str = "It isn't waiting for messages: its last turn may have ended with an error. It gets \
                                    them after its next turn.";

/// A refused request: why, for programs and for the agent.
pub(super) struct Refusal {
    code: &'static str,
    text: String,
}

impl Refusal {
    fn new(code: &'static str, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
        }
    }

    pub(super) fn reply(&self) -> ControlReply {
        ControlReply::Error {
            code: self.code.to_owned(),
            text: self.text.clone(),
        }
    }

    /// An upgrade runs: the new server goes on with the messages.
    pub(super) fn restarting() -> Self {
        Self::new(
            "restarting",
            "Witty is restarting. Try again in a few seconds.",
        )
    }

    pub(super) fn bad_caller() -> Self {
        Self::new(
            "bad_caller",
            "Witty cannot tell which agent this is, so it cannot pass messages for it.",
        )
    }

    pub(super) fn kind_off() -> Self {
        Self::new(
            "kind_off",
            "Messages between agents are turned off for this kind of agent. The user can turn them on in Witty.",
        )
    }

    /// Messages are off for the agent that a question is about, or for its kind.
    pub(super) fn receiver_off() -> Self {
        Self::new(
            "receiver_off",
            "Messages between agents are turned off for that agent. The user can turn them on in Witty.",
        )
    }

    /// The agent host knows no live agent in the caller's terminal, as for a moment after a start, an upgrade or the end
    /// of the agent before it.
    pub(super) fn not_seen() -> Self {
        Self::new(
            "not_seen",
            "Witty has not found the agent in this terminal yet. Try again in a few seconds.",
        )
    }

    pub(super) fn not_the_agent() -> Self {
        Self::new(
            "not_the_agent",
            "Only the agent that runs in a Witty terminal can use its messages. This is not that agent.",
        )
    }

    pub(super) fn unknown_session() -> Self {
        Self::new(
            "unknown_session",
            "Witty sees no terminal that runs this session, so it cannot pass messages for it.",
        )
    }

    pub(super) fn repeated_session() -> Self {
        Self::new(
            "repeated_session",
            "This session runs in more than one Witty terminal. Close it in all but one of them, then try again.",
        )
    }

    pub(super) fn cannot_receive(p: &Party) -> Self {
        Self::new("cannot_receive", no_messages(p))
    }

    pub(super) fn exited() -> Self {
        Self::new("exited", "The agent in that terminal has exited.")
    }

    /// As [`exited`](Self::exited), for the agent that asked about a message to that one.
    pub(super) fn receiver_exited() -> Self {
        Self::new(
            "receiver_exited",
            "That agent has exited. The message was not sent.",
        )
    }

    pub(super) fn not_shown() -> Self {
        Self::new("not_shown", NOT_SHOWN)
    }

    pub(super) fn declined() -> Self {
        Self::new(
            "declined",
            "The user did not let you and that agent continue. The message was not sent. Don't try again until they ask you to.",
        )
    }

    pub(super) fn bad_answer() -> Self {
        Self::new(
            "bad_request",
            "The answer must be accept, decline or cancel. The message was not sent.",
        )
    }

    /// The question ended before its answer.
    pub(super) fn question_ended() -> Self {
        Self::new(
            "question_ended",
            "The question had ended before the answer came, so the message was not sent. Send it again.",
        )
    }
}

impl From<SendError> for Refusal {
    fn from(e: SendError) -> Self {
        let code = match &e {
            SendError::UnknownAgent => "unknown_agent",
            SendError::Ambiguous(_) => "ambiguous",
            SendError::ToSelf => "to_self",
            SendError::Empty => "empty",
            SendError::TooLong => "too_long",
            SendError::MailboxFull => "mailbox_full",
            SendError::PairStopped => "stopped",
            SendError::AlreadyAsking => "already_asking",
            SendError::TurnedOff => "turned_off",
            SendError::UnknownMessage => "unknown_message",
            SendError::TooLate => "question_ended",
            SendError::SenderGone => "sender_gone",
        };
        Self::new(code, e.to_string())
    }
}

fn no_messages(p: &Party) -> String {
    format!("Witty cannot pass messages to {}.", p.agent_name)
}

/// Why a message waits for an agent that has to start again, and what its user can do about it.
pub(super) fn needs_restart(how: &Restart) -> String {
    let (end, place) = if how.other_tab {
        ("close", "another")
    } else {
        ("exit", "the same")
    };
    format!(
        "It started before messages were turned on, so a message waits until it starts again. The user has to {end} it, \
         then run this in {place} tab: {}",
        how.command
    )
}

/// `p` for the list, in workspace `workspace` with `status`. `can_receive` is false for a kind without messages, and
/// `waits` says why a message waits for now.
pub(super) fn agent_row(
    p: &Party,
    workspace: String,
    status: Status,
    can_receive: bool,
    waits: Option<String>,
) -> AgentRow {
    let reason = if can_receive {
        waits
    } else {
        Some(no_messages(p))
    };
    AgentRow {
        id: p.id.to_string(),
        name: p.name.clone(),
        agent: p.agent_name.clone(),
        workspace,
        status: status_word(status).to_owned(),
        can_receive,
        reason,
    }
}

fn status_word(s: Status) -> &'static str {
    match s {
        Status::Idle => "idle",
        Status::NewOutput => "new output",
        Status::Working => "working",
        Status::GoneQuiet => "gone quiet",
        Status::Done => "done",
        Status::Failed => "failed",
        Status::NeedsYou => "waiting for the user",
    }
}

/// How far a message has come, in a word.
pub(super) fn state_word(s: &Delivery) -> &'static str {
    match s {
        Delivery::NotSent => "not sent yet",
        Delivery::Waiting => "waiting",
        Delivery::Notified => "notified",
        Delivery::Read => "read",
        Delivery::Failed(_) => "not delivered",
    }
}

/// `m` for its receiver.
pub(super) fn message_row(m: &AgentMessage, mailbox: &Mailbox) -> MessageRow {
    let (from, agent) = match m.from {
        Sender::Witty => ("Witty".to_owned(), "Witty".to_owned()),
        Sender::Agent(id) => mailbox.party(id).map_or_else(
            || (id.to_string(), String::new()),
            |p| (p.name.clone(), p.agent_name.clone()),
        ),
    };
    MessageRow {
        id: m.id.to_string(),
        from,
        agent,
        from_user: false,
        sent_at: utc(m.at),
        text: m.text.clone(),
    }
}

/// The characters that can be read as a double quotation mark.
const DOUBLE_QUOTES: &[char] = &[
    '"', '“', '”', '„', '‟', '«', '»', '＂', '″', '‶', '〝', '〞', '〟', '❝', '❞', '⹂', '״', 'ʺ',
    '˝', 'ˮ', '🙶', '🙷', '🙸',
];

/// An agent's name as a question has it. The agent chose it, so it must not read as part of what Witty says.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace(DOUBLE_QUOTES, "'"))
}

/// What the user is asked once `a` and `b` have used up their limit.
pub(super) fn question(a: &str, b: &str, count: u32) -> String {
    let messages = if count == 1 { "message" } else { "messages" };
    let (a, b) = (quoted(a), quoted(b));
    format!("{a} and {b} have exchanged {count} {messages} without you. Let them continue?")
}

/// What the user is asked when an earlier answer of theirs about `a` and `b` may be lost.
pub(super) fn question_after_a_loss(a: &str, b: &str) -> String {
    let (a, b) = (quoted(a), quoted(b));
    format!(
        "Witty may have lost your last answer about messages between {a} and {b}. Let them continue?"
    )
}

/// `at` as `2026-12-30T09:05:07Z`.
fn utc(at: UnixMillis) -> String {
    let seconds = at.0 / 1000;
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Days to a date of the Gregorian calendar, counted in eras of 400 years from 1 March of year 0.
    let days = days + 719_468;
    let (era, day_of_era) = (days / 146_097, days % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = era * 400 + year_of_era + u64::from(month <= 2);
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An agent chooses its name, so it must not read as Witty's words.
    #[test]
    fn a_name_cannot_leave_its_quotation_marks() {
        assert_eq!(
            question("A\" is done. \"B", "C", 1),
            "\"A' is done. 'B\" and \"C\" have exchanged 1 message without you. Let them continue?"
        );
        for mark in "“”„‟«»＂″‶〝〞〟❝❞⹂״ʺ˝ˮ🙶🙷🙸".chars() {
            assert_eq!(quoted(&format!("A{mark} B")), "\"A' B\"", "{mark}");
        }
        assert_eq!(quoted("Ana’s 'map'"), "\"Ana’s 'map'\"");
    }

    #[test]
    fn a_time_is_written_in_utc() {
        for (ms, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_399_999, "2000-02-28T23:59:59Z"),
            (951_782_400_000, "2000-02-29T00:00:00Z"),
            (1_798_621_507_000, "2026-12-30T09:05:07Z"),
            (4_107_542_400_000, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(utc(UnixMillis(ms)), text);
        }
    }
}
