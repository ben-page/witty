//! The control socket's requests and replies, and the lines they travel in.
//!
//! No `Debug` output or error here holds a message's text: both reach logs.

use std::fmt;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use witty_platform::{Stream, set_read_timeout, set_write_timeout};

/// Longest request line, newline excluded: 16 KiB of message text can grow six times when escaped.
pub(super) const REQUEST_LINE_MAX: usize = 128 * 1024;
/// Longest reply line, newline excluded: an agent is sent up to 20 unread messages, each of up to 16 KiB, which can
/// grow six times when escaped. It can hold more once replies to it were lost: see [`ControlReply::messages`].
pub(super) const REPLY_LINE_MAX: usize = 4 * 1024 * 1024;

/// Who sends a request, as its agent's adapter identifies it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Caller {
    /// The adapter's id.
    pub adapter: String,
    /// The terminal its environment names, for an agent identified that way.
    pub terminal: Option<u64>,
    /// The agent session its call names, for an agent identified that way.
    pub thread: Option<String>,
}

/// What a client asks. `Debug` leaves out what the agent wrote.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ControlRequest {
    /// The other open agents.
    List {
        /// Who asks.
        caller: Caller,
    },
    /// Sends a message.
    Send {
        /// Who sends it.
        caller: Caller,
        /// The receiver's id or exact name.
        to: String,
        /// The message.
        text: String,
    },
    /// Sends a message to the sender of another.
    Reply {
        /// Who sends it.
        caller: Caller,
        /// The message it answers.
        message_id: String,
        /// The message.
        text: String,
    },
    /// The messages waiting for the caller, which are then read.
    Read {
        /// Who asks.
        caller: Caller,
    },
    /// The user's answer to the [`ControlReply::Ask`] that came on this connection.
    Answer {
        /// `accept`, `decline` or `cancel`.
        action: String,
    },
    /// Waits for a notice, for as long as it takes.
    Wait {
        /// Who waits.
        caller: Caller,
        /// Whether it waited before, lost its server and connected again.
        #[serde(default)]
        reconnecting: bool,
    },
}

/// What the server answers. Any reply but [`Ask`](Self::Ask) is the last to its request, and the connection then
/// closes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ControlReply {
    /// The other open agents.
    Agents {
        /// One row each.
        agents: Vec<AgentRow>,
    },
    /// The message was taken.
    Sent {
        /// Its id.
        id: String,
        /// How far it has come.
        state: String,
    },
    /// The caller's unread messages, oldest first ([`ControlReply::messages`]).
    Messages {
        /// One row each.
        messages: Vec<MessageRow>,
        /// More are unread, which did not fit.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        more: bool,
    },
    /// The user must answer this first, with a [`ControlRequest::Answer`] on the same connection.
    Ask {
        /// The question.
        question: String,
    },
    /// A waiter's agent has messages to read.
    Notice {
        /// What to tell the agent: a fixed text, never a message's.
        text: String,
    },
    /// Another waiter of the same agent took this one's place.
    Replaced,
    /// The request was refused.
    Error {
        /// The reason for programs. The listener itself answers:
        /// - `busy`: all its slots are taken.
        /// - `bad_request`: not a valid request, or not one this connection takes now.
        /// - `unknown_op`: a request this build does not know.
        /// - `too_long`: the request's line is over the limit.
        /// - `restarting`: the server stopped before it took the request, which can be sent again.
        /// - `unanswered`: the server let go of the request without a reply. It may have carried it out.
        /// - `reply_too_long`: the reply's line is over the limit.
        ///
        /// The server's own say why it did not do what was asked. Three of them pass by themselves, so the request can be
        /// sent again after a moment: `restarting`; `not_seen`, when it has not found the agent in the caller's terminal
        /// yet; and `unknown_session`, when it has not found the caller's session, which can also be outside Witty.
        code: String,
        /// The reason for people and agents.
        text: String,
    },
}

/// An open agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRow {
    /// Its id.
    pub id: String,
    /// Its terminal's title.
    pub name: String,
    /// The agent program's name.
    pub agent: String,
    /// Its workspace's name.
    pub workspace: String,
    /// What it is doing.
    pub status: String,
    /// Whether it can receive messages.
    pub can_receive: bool,
    /// Why it cannot, or why a message waits for now.
    pub reason: Option<String>,
}

/// A message. `Debug` leaves out its text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageRow {
    /// Its id.
    pub id: String,
    /// The sender's name.
    pub from: String,
    /// The sender's agent program.
    pub agent: String,
    /// Always false: a message never comes from the user.
    pub from_user: bool,
    /// When it was sent.
    pub sent_at: String,
    /// The message.
    pub text: String,
}

/// Text as `Debug` shows it: its length.
struct Hidden<'a>(&'a str);

impl fmt::Debug for Hidden<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{} bytes>", self.0.len())
    }
}

impl fmt::Debug for ControlRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::List { caller } => f.debug_struct("List").field("caller", caller).finish(),
            Self::Send { caller, to, text } => f
                .debug_struct("Send")
                .field("caller", caller)
                .field("to", &Hidden(to))
                .field("text", &Hidden(text))
                .finish(),
            Self::Reply {
                caller,
                message_id,
                text,
            } => f
                .debug_struct("Reply")
                .field("caller", caller)
                .field("message_id", &Hidden(message_id))
                .field("text", &Hidden(text))
                .finish(),
            Self::Read { caller } => f.debug_struct("Read").field("caller", caller).finish(),
            Self::Answer { action } => f
                .debug_struct("Answer")
                .field("action", &Hidden(action))
                .finish(),
            Self::Wait {
                caller,
                reconnecting,
            } => f
                .debug_struct("Wait")
                .field("caller", caller)
                .field("reconnecting", reconnecting)
                .finish(),
        }
    }
}

impl fmt::Debug for MessageRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            id,
            from,
            agent,
            from_user,
            sent_at,
            text,
        } = self;
        f.debug_struct("MessageRow")
            .field("id", id)
            .field("from", from)
            .field("agent", agent)
            .field("from_user", from_user)
            .field("sent_at", sent_at)
            .field("text", &Hidden(text))
            .finish()
    }
}

/// The `op` of every request this build knows.
const OPS: [&str; 6] = ["list", "send", "reply", "read", "answer", "wait"];

impl ControlRequest {
    /// The request in `line`, or the reply that refuses it.
    pub(super) fn parse(line: &[u8]) -> Result<Self, ControlReply> {
        // The parser's own error could quote the line.
        serde_json::from_slice(line).map_err(|_| {
            let line: Value = serde_json::from_slice(line).unwrap_or_default();
            match line.get("op").and_then(Value::as_str) {
                Some(op) if !OPS.contains(&op) => ControlReply::error(
                    "unknown_op",
                    "This version of Witty does not know this request. A newer one may.",
                ),
                _ => ControlReply::error("bad_request", "Witty cannot read this request."),
            }
        })
    }
}

/// The error of a request that the server let go of without a reply.
pub(super) const UNANSWERED: &str = "unanswered";

/// What the agent is told when the user has to be asked and was not, by the server and by an agent's MCP server alike.
pub const NOT_SHOWN: &str = "The user has to allow more messages between you and that agent, and could not be asked here. The message was not sent. Tell the user: pressing Enter in this terminal allows it. Then send it again.";

/// The errors of requests that were not taken.
const NOT_TAKEN: [&str; 4] = ["restarting", "busy", "not_seen", "unknown_session"];

/// Counts what is written to it.
struct Count(usize);

impl Write for Count {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// How many bytes `value` takes as JSON.
fn json_len(value: &impl Serialize) -> usize {
    let mut count = Count(0);
    // Nothing here fails to be written.
    let _ = serde_json::to_writer(&mut count, value);
    count.0
}

impl ControlReply {
    /// The reply with as many of `rows`, from the first on, as fit one line. The first is always among them: the longest
    /// message the server takes fits by far, and one that did not would otherwise keep those behind it back for good.
    pub fn messages(rows: impl IntoIterator<Item = MessageRow>) -> Self {
        Self::messages_within(rows, REPLY_LINE_MAX)
    }

    fn messages_within(rows: impl IntoIterator<Item = MessageRow>, max: usize) -> Self {
        let mut messages = Vec::new();
        let mut more = false;
        let mut len = json_len(&Self::Messages {
            messages: Vec::new(),
            more: true,
        });
        for row in rows {
            // With its comma.
            len += json_len(&row) + 1;
            if len > max && !messages.is_empty() {
                more = true;
                break;
            }
            messages.push(row);
        }
        Self::Messages { messages, more }
    }

    /// Whether this refuses a request before anything of it was done, for a reason that can pass by itself: the request
    /// can be sent again after a moment.
    #[must_use]
    pub fn is_not_taken(&self) -> bool {
        matches!(self, Self::Error { code, .. } if NOT_TAKEN.contains(&code.as_str()))
    }

    /// Whether the server let go of the request without a reply: it may have been carried out.
    #[must_use]
    pub fn is_unanswered(&self) -> bool {
        matches!(self, Self::Error { code, .. } if code == UNANSWERED)
    }

    pub(super) fn error(code: &str, text: &str) -> Self {
        Self::Error {
            code: code.to_owned(),
            text: text.to_owned(),
        }
    }
}

/// Reads lines of at most `max` bytes from a stream. Bytes past a line are kept for the next.
pub(super) struct LineReader {
    max: usize,
    buf: Vec<u8>,
    /// How much of `buf` is known to hold no newline.
    scanned: usize,
}

impl LineReader {
    pub(super) fn new(max: usize) -> Self {
        Self {
            max,
            buf: Vec::new(),
            scanned: 0,
        }
    }

    /// The next line without its newline, waiting for `timeout` in all (`None`: for ever). `None` at the end of
    /// the stream, which also drops an unfinished line.
    ///
    /// # Errors
    /// `InvalidData` for a line over the limit, `TimedOut`, or the read's own failure.
    pub(super) fn next(
        &mut self,
        stream: &Stream,
        timeout: Option<Duration>,
    ) -> io::Result<Option<Vec<u8>>> {
        let deadline = timeout.map(|t| Instant::now() + t);
        if deadline.is_none() {
            set_read_timeout(stream, None)?;
        }
        let mut chunk = [0u8; 4096];
        loop {
            let newline = self.buf[self.scanned..].iter().position(|&b| b == b'\n');
            let end = newline.map_or(self.buf.len(), |at| self.scanned + at);
            if end > self.max {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "a line over the limit",
                ));
            }
            if newline.is_some() {
                let rest = self.buf.split_off(end + 1);
                self.buf.truncate(end);
                self.scanned = 0;
                return Ok(Some(std::mem::replace(&mut self.buf, rest)));
            }
            self.scanned = end;
            if let Some(deadline) = deadline {
                set_read_timeout(stream, Some(time_left(deadline)?))?;
            }
            let mut reader = stream;
            match reader.read(&mut chunk) {
                Ok(0) => return Ok(None),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                // A timed out read ends the wait at the top of the loop.
                Err(e) if is_retry(&e) => {}
                Err(e) => return Err(e),
            }
        }
    }
}

/// `value` as a line, newline included.
///
/// # Errors
/// `InvalidInput` when the line is longer than `max` bytes.
pub(super) fn to_line(value: &impl Serialize, max: usize) -> io::Result<Vec<u8>> {
    // The error's own text could quote the value.
    let mut line = serde_json::to_vec(value)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "not writable as JSON"))?;
    if line.len() > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "longer than a line may be",
        ));
    }
    line.push(b'\n');
    Ok(line)
}

/// Writes `line`, giving up once `timeout` has passed in all.
///
/// # Errors
/// `TimedOut`, or the write's own failure.
pub(super) fn write_line(stream: &Stream, mut line: &[u8], timeout: Duration) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    while !line.is_empty() {
        set_write_timeout(stream, Some(time_left(deadline)?))?;
        let mut writer = stream;
        match writer.write(line) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => line = &line[n..],
            Err(e) if is_retry(&e) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn time_left(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(|| io::ErrorKind::TimedOut.into())
}

/// Whether to look at the deadline and try again: interrupted, or the socket's own timeout passed.
fn is_retry(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "the launch code is 0000";

    fn caller() -> Caller {
        Caller {
            adapter: "claude-code".to_owned(),
            terminal: Some(7),
            thread: None,
        }
    }

    #[test]
    fn only_a_refusal_that_can_pass_is_not_taken() {
        for (code, not_taken) in [
            ("restarting", true),
            ("busy", true),
            ("not_seen", true),
            ("unknown_session", true),
            ("unanswered", false),
            ("not_the_agent", false),
            ("a later one", false),
        ] {
            let reply = ControlReply::error(code, "restarting");
            assert_eq!(reply.is_not_taken(), not_taken, "{code}");
            assert_eq!(reply.is_unanswered(), code == "unanswered", "{code}");
        }
        assert!(!ControlReply::Replaced.is_not_taken());
        assert!(!ControlReply::Replaced.is_unanswered());
    }

    fn requests() -> Vec<(ControlRequest, &'static str)> {
        let caller_json = r#"{"adapter":"claude-code","terminal":7,"thread":null}"#;
        let with = |rest: &str| -> &'static str {
            Box::leak(rest.replace("CALLER", caller_json).into_boxed_str())
        };
        vec![
            (
                ControlRequest::List { caller: caller() },
                with(r#"{"op":"list","caller":CALLER}"#),
            ),
            (
                ControlRequest::Send {
                    caller: caller(),
                    to: "a2".to_owned(),
                    text: SECRET.to_owned(),
                },
                with(r#"{"op":"send","caller":CALLER,"to":"a2","text":"the launch code is 0000"}"#),
            ),
            (
                ControlRequest::Reply {
                    caller: caller(),
                    message_id: "m3".to_owned(),
                    text: SECRET.to_owned(),
                },
                with(
                    r#"{"op":"reply","caller":CALLER,"message_id":"m3","text":"the launch code is 0000"}"#,
                ),
            ),
            (
                ControlRequest::Read { caller: caller() },
                with(r#"{"op":"read","caller":CALLER}"#),
            ),
            (
                ControlRequest::Answer {
                    action: "accept".to_owned(),
                },
                r#"{"op":"answer","action":"accept"}"#,
            ),
            (
                ControlRequest::Wait {
                    caller: caller(),
                    reconnecting: true,
                },
                with(r#"{"op":"wait","caller":CALLER,"reconnecting":true}"#),
            ),
        ]
    }

    /// The lines are a contract with clients of other builds: a change here breaks them.
    #[test]
    fn requests_have_their_agreed_form() {
        for (request, line) in requests() {
            assert_eq!(serde_json::to_string(&request).unwrap(), line);
            assert_eq!(ControlRequest::parse(line.as_bytes()), Ok(request));
        }
    }

    #[test]
    fn replies_have_their_agreed_form() {
        let agent = AgentRow {
            id: "a2".to_owned(),
            name: "Price API".to_owned(),
            agent: "Codex".to_owned(),
            workspace: "shop".to_owned(),
            status: "idle".to_owned(),
            can_receive: false,
            reason: Some("off".to_owned()),
        };
        let text = |s: &str| s.to_owned();
        let replies = [
            (
                ControlReply::Agents {
                    agents: vec![agent],
                },
                r#"{"op":"agents","agents":[{"id":"a2","name":"Price API","agent":"Codex","workspace":"shop","status":"idle","can_receive":false,"reason":"off"}]}"#,
            ),
            (
                ControlReply::Sent {
                    id: text("m3"),
                    state: text("sent"),
                },
                r#"{"op":"sent","id":"m3","state":"sent"}"#,
            ),
            (
                ControlReply::Messages {
                    messages: vec![message(text("hi"))],
                    more: false,
                },
                r#"{"op":"messages","messages":[{"id":"m3","from":"Dashboards","agent":"Claude Code","from_user":false,"sent_at":"2026-12-30T10:00:00Z","text":"hi"}]}"#,
            ),
            (
                ControlReply::Messages {
                    messages: vec![],
                    more: true,
                },
                r#"{"op":"messages","messages":[],"more":true}"#,
            ),
            (
                ControlReply::Ask {
                    question: text("Go on?"),
                },
                r#"{"op":"ask","question":"Go on?"}"#,
            ),
            (
                ControlReply::Notice {
                    text: text("Mail."),
                },
                r#"{"op":"notice","text":"Mail."}"#,
            ),
            (ControlReply::Replaced, r#"{"op":"replaced"}"#),
            (
                ControlReply::error("busy", "Later."),
                r#"{"op":"error","code":"busy","text":"Later."}"#,
            ),
        ];
        for (reply, line) in replies {
            assert_eq!(serde_json::to_string(&reply).unwrap(), line);
            assert_eq!(serde_json::from_str::<ControlReply>(line).unwrap(), reply);
        }
    }

    fn message(text: String) -> MessageRow {
        MessageRow {
            id: "m3".to_owned(),
            from: "Dashboards".to_owned(),
            agent: "Claude Code".to_owned(),
            from_user: false,
            sent_at: "2026-12-30T10:00:00Z".to_owned(),
            text,
        }
    }

    #[test]
    fn a_request_without_the_optional_fields_or_with_unknown_ones_is_read() {
        assert_eq!(
            ControlRequest::parse(
                br#"{"later":[1],"op":"wait","caller":{"adapter":"codex","later":{}}}"#
            ),
            Ok(ControlRequest::Wait {
                caller: Caller {
                    adapter: "codex".to_owned(),
                    terminal: None,
                    thread: None,
                },
                reconnecting: false,
            })
        );
    }

    #[test]
    fn a_refused_line_says_why_and_never_quotes_it() {
        for (line, want) in [
            ("the launch code is 0000", "bad_request"),
            (r#"["the launch code is 0000"]"#, "bad_request"),
            (r#"{"text":"the launch code is 0000"}"#, "bad_request"),
            (
                r#"{"op":"list","caller":"the launch code is 0000"}"#,
                "bad_request",
            ),
            (r#"{"op":"the launch code is 0000"}"#, "unknown_op"),
            (
                r#"{"op":"start","x":"the launch code is 0000"}"#,
                "unknown_op",
            ),
        ] {
            let Err(ControlReply::Error { code, text }) = ControlRequest::parse(line.as_bytes())
            else {
                panic!("{line} was read");
            };
            assert_eq!(code, want, "{line}");
            assert!(!text.is_empty() && !text.contains("launch"), "{text}");
        }
    }

    /// A known request that is malformed is not taken for one of a later build.
    #[test]
    fn every_request_is_a_known_op() {
        for (request, _) in requests() {
            let mut line = serde_json::to_value(&request).unwrap();
            line["caller"] = Value::from(1);
            line["action"] = Value::from(1);
            assert_eq!(
                ControlRequest::parse(line.to_string().as_bytes()),
                Err(ControlReply::error(
                    "bad_request",
                    "Witty cannot read this request."
                ))
            );
        }
    }

    #[test]
    fn debug_output_holds_no_message_text() {
        for (request, _) in requests() {
            let shown = format!("{request:?}");
            assert!(!shown.contains("launch"), "{shown}");
        }
        let shown = format!(
            "{:?}",
            ControlReply::Messages {
                messages: vec![message(SECRET.to_owned())],
                more: false,
            }
        );
        assert!(shown.contains("m3") && !shown.contains("launch"), "{shown}");
    }

    /// The longest texts the mailbox takes, all control characters, fit the lines.
    #[test]
    fn the_longest_messages_fit_a_line() {
        let text = "\u{1}".repeat(witty_core::messaging::MAX_MESSAGE_TEXT);
        let send = ControlRequest::Send {
            caller: caller(),
            to: "a2".to_owned(),
            text: text.clone(),
        };
        assert!(to_line(&send, REQUEST_LINE_MAX).is_ok());
        let rows = || std::iter::repeat_with(|| message(text.clone()));
        let read = ControlReply::messages(rows().take(witty_core::messaging::MAX_UNREAD));
        assert!(matches!(read, ControlReply::Messages { more: false, .. }));
        assert!(to_line(&read, REPLY_LINE_MAX).is_ok());

        let read = ControlReply::messages(rows());
        let ControlReply::Messages { messages, more } = &read else {
            panic!("{read:?}");
        };
        assert!(*more && messages.len() > witty_core::messaging::MAX_UNREAD);
        let line = to_line(&read, REPLY_LINE_MAX).unwrap();
        assert!(line.len() + json_len(&messages[0]) > REPLY_LINE_MAX, "full");
    }

    #[test]
    fn a_reply_takes_the_rows_that_fit_to_the_byte() {
        let rows = || ["a", "\n\u{1}é", "ccc"].map(|t| message(t.to_owned()));
        let whole = to_line(&ControlReply::messages(rows()), REPLY_LINE_MAX).unwrap();
        // The newline is no part of it, and the last comma and `more` are counted though they are not there.
        let max = whole.len() - 1 + 1 + r#","more":true"#.len();
        for (max, count) in [(max, 3), (max - 1, 2), (1, 1)] {
            let ControlReply::Messages { messages, more } =
                ControlReply::messages_within(rows(), max)
            else {
                panic!("other reply");
            };
            assert_eq!(messages[..], rows()[..count]);
            assert_eq!(more, count < 3, "{max}");
        }
        assert_eq!(
            ControlReply::messages([]),
            ControlReply::Messages {
                messages: vec![],
                more: false
            }
        );
    }
}
