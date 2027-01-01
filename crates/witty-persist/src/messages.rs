//! The JSON-backed [`MailboxStore`].

use crate::versioned::{JsonFormat, VersionedJsonFile, no_older_version};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use witty_core::messaging::{
    AgentMessage, AgentProcess, Delivery, MessageId, Pair, PairStop, Party, PartyId, SavedMailbox,
    Sender, Undelivered,
};
use witty_core::{AdapterId, AgentSessionId, MailboxStore, StoreError, TerminalId, UnixMillis};

const FILE_NAME: &str = "agent-messages.json";

/// Stores the messages between agents, and who they are between, in `<dir>/agent-messages.json`, readable by the
/// user only. A missing file loads empty; a damaged one is moved aside and reported as
/// [`StoreError::Corrupt`], which quotes nothing of it. One that cannot be read, or not be moved, is set aside by the
/// next save, which fails if it can't be. A rejected session id is dropped from its party, and a party
/// whose adapter id core rejects is dropped, each logged; the rest loads.
/// [`Mailbox::restore`](witty_core::messaging::Mailbox::restore) then drops every message to or from a dropped party.
pub struct JsonMailboxStore {
    file: VersionedJsonFile<MailboxFormat>,
}

impl JsonMailboxStore {
    /// A store keeping its file in `dir`.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self {
            file: VersionedJsonFile::new(dir.join(FILE_NAME)),
        }
    }
}

/// `agent-messages.json`, at version 3. Version 1 had no failures of its own for a question that ended without an
/// answer, and version 2 did not say which agents only remember their session.
struct MailboxFormat;

impl JsonFormat for MailboxFormat {
    const VERSION: u32 = 3;
    /// Set before the first version bump, so that a build put back for a while still saves messages. No merge: each
    /// build issues its own ids, and joining two histories would confuse them and bring back what was since read,
    /// dropped or allowed. The latest mailbox wins whole.
    const SAVES_BESIDE: bool = true;
    const PRIVATE_CONTENT: bool = true;
    type Body = BodyDto;

    fn migrate(from: u32, body: Value) -> Result<Value, serde_json::Error> {
        match from {
            // Version 2 only added words for a failure, and version 3 a field that is false when it is missing.
            1 | 2 => Ok(body),
            _ => Err(no_older_version(from)),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct BodyDto {
    parties: Vec<PartyDto>,
    messages: Vec<MessageDto>,
    pairs: Vec<PairDto>,
    last_party: u64,
    last_message: u64,
    /// Only in the last save of a server that handed over to a newer one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handed_over_by: Option<ProcessDto>,
}

#[derive(Serialize, Deserialize)]
struct PartyDto {
    id: u64,
    adapter: String,
    agent_name: String,
    name: String,
    tab_name: Option<String>,
    session: Option<String>,
    /// Since version 3.
    #[serde(default)]
    session_remembered: bool,
    process: Option<ProcessDto>,
    terminal: Option<u64>,
    enabled: bool,
}

#[derive(Serialize, Deserialize)]
struct ProcessDto {
    pid: u32,
    start_ticks: u64,
}

#[derive(Serialize, Deserialize)]
struct MessageDto {
    id: u64,
    from: SenderDto,
    to: u64,
    text: String,
    at: u64,
    reply_to: Option<u64>,
    state: StateDto,
}

#[derive(PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SenderDto {
    Agent(u64),
    Witty,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StateDto {
    NotSent,
    Waiting,
    Notified,
    Read,
    Failed(UndeliveredDto),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum UndeliveredDto {
    Closed,
    SessionChanged,
    Discarded,
    UserStopped,
    AgentExited,
    Unanswered,
    Wake(String),
}

#[derive(Serialize, Deserialize)]
struct PairDto {
    a: u64,
    b: u64,
    count: u32,
    stopped: Option<StopDto>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StopDto {
    Asked(u64),
    View,
}

impl From<&Party> for PartyDto {
    fn from(p: &Party) -> Self {
        // Every field is named, so a new one does not compile until it is saved.
        let Party {
            id,
            adapter,
            agent_name,
            name,
            tab_name,
            session,
            session_remembered,
            process,
            terminal,
            enabled,
        } = p;
        Self {
            id: id.get(),
            adapter: adapter.as_str().to_owned(),
            agent_name: agent_name.clone(),
            name: name.clone(),
            tab_name: tab_name.clone(),
            session: session.as_ref().map(|s| s.as_str().to_owned()),
            session_remembered: *session_remembered,
            process: process.map(Into::into),
            terminal: terminal.map(TerminalId::get),
            enabled: *enabled,
        }
    }
}

impl PartyDto {
    /// The party, if core accepts its adapter id. A rejected id is logged by its size: the file's text may be
    /// anything. `messages` are the file's, to say how many go with a dropped party.
    fn into_core(self, messages: &[MessageDto]) -> Option<Party> {
        let adapter = AdapterId::new(&self.adapter)
            .inspect_err(|e| {
                let lost = messages
                    .iter()
                    .filter(|m| m.to == self.id || m.from == SenderDto::Agent(self.id))
                    .count();
                tracing::warn!(
                    party = self.id,
                    adapter_bytes = self.adapter.len(),
                    messages = lost,
                    error = %e,
                    "dropped a stored agent core rejects, and with it its messages"
                );
            })
            .ok()?;
        let session = self.session.and_then(|s| {
            let bytes = s.len();
            AgentSessionId::new(&s)
                .inspect_err(|e| {
                    tracing::warn!(
                        party = self.id,
                        session_bytes = bytes,
                        error = %e,
                        "dropped a stored agent's session id core rejects"
                    );
                })
                .ok()
        });
        Some(Party {
            id: PartyId::from(self.id),
            adapter,
            agent_name: self.agent_name,
            name: self.name,
            tab_name: self.tab_name,
            session,
            session_remembered: self.session_remembered,
            process: self.process.map(Into::into),
            terminal: self.terminal.map(TerminalId::from),
            enabled: self.enabled,
        })
    }
}

impl From<AgentProcess> for ProcessDto {
    fn from(p: AgentProcess) -> Self {
        let AgentProcess { pid, start_ticks } = p;
        Self { pid, start_ticks }
    }
}

impl From<ProcessDto> for AgentProcess {
    fn from(p: ProcessDto) -> Self {
        Self {
            pid: p.pid,
            start_ticks: p.start_ticks,
        }
    }
}

impl From<&AgentMessage> for MessageDto {
    fn from(m: &AgentMessage) -> Self {
        let AgentMessage {
            id,
            from,
            to,
            text,
            at,
            reply_to,
            state,
        } = m;
        Self {
            id: id.get(),
            from: match from {
                Sender::Agent(p) => SenderDto::Agent(p.get()),
                Sender::Witty => SenderDto::Witty,
            },
            to: to.get(),
            text: text.clone(),
            at: at.0,
            reply_to: reply_to.map(MessageId::get),
            state: match state {
                Delivery::NotSent => StateDto::NotSent,
                Delivery::Waiting => StateDto::Waiting,
                Delivery::Notified => StateDto::Notified,
                Delivery::Read => StateDto::Read,
                Delivery::Failed(why) => StateDto::Failed(match why {
                    Undelivered::Closed => UndeliveredDto::Closed,
                    Undelivered::SessionChanged => UndeliveredDto::SessionChanged,
                    Undelivered::Discarded => UndeliveredDto::Discarded,
                    Undelivered::UserStopped => UndeliveredDto::UserStopped,
                    Undelivered::AgentExited => UndeliveredDto::AgentExited,
                    Undelivered::Unanswered => UndeliveredDto::Unanswered,
                    Undelivered::Wake(reason) => UndeliveredDto::Wake(reason.clone()),
                }),
            },
        }
    }
}

impl From<MessageDto> for AgentMessage {
    fn from(m: MessageDto) -> Self {
        Self {
            id: m.id.into(),
            from: match m.from {
                SenderDto::Agent(p) => Sender::Agent(p.into()),
                SenderDto::Witty => Sender::Witty,
            },
            to: m.to.into(),
            text: m.text,
            at: UnixMillis(m.at),
            reply_to: m.reply_to.map(Into::into),
            state: match m.state {
                StateDto::NotSent => Delivery::NotSent,
                StateDto::Waiting => Delivery::Waiting,
                StateDto::Notified => Delivery::Notified,
                StateDto::Read => Delivery::Read,
                StateDto::Failed(why) => Delivery::Failed(match why {
                    UndeliveredDto::Closed => Undelivered::Closed,
                    UndeliveredDto::SessionChanged => Undelivered::SessionChanged,
                    UndeliveredDto::Discarded => Undelivered::Discarded,
                    UndeliveredDto::UserStopped => Undelivered::UserStopped,
                    UndeliveredDto::AgentExited => Undelivered::AgentExited,
                    UndeliveredDto::Unanswered => Undelivered::Unanswered,
                    UndeliveredDto::Wake(reason) => Undelivered::Wake(reason),
                }),
            },
        }
    }
}

impl From<&Pair> for PairDto {
    fn from(p: &Pair) -> Self {
        let Pair {
            a,
            b,
            count,
            stopped,
        } = *p;
        Self {
            a: a.get(),
            b: b.get(),
            count,
            stopped: stopped.map(|by| match by {
                PairStop::Asked(p) => StopDto::Asked(p.get()),
                PairStop::View => StopDto::View,
            }),
        }
    }
}

impl From<PairDto> for Pair {
    fn from(p: PairDto) -> Self {
        Self {
            a: p.a.into(),
            b: p.b.into(),
            count: p.count,
            stopped: p.stopped.map(|by| match by {
                StopDto::Asked(p) => PairStop::Asked(p.into()),
                StopDto::View => PairStop::View,
            }),
        }
    }
}

impl MailboxStore for JsonMailboxStore {
    fn load(&self) -> Result<SavedMailbox, StoreError> {
        Ok(self
            .file
            .load()?
            .map_or_else(SavedMailbox::default, |body| SavedMailbox {
                parties: body
                    .parties
                    .into_iter()
                    .filter_map(|p| p.into_core(&body.messages))
                    .collect(),
                messages: body.messages.into_iter().map(Into::into).collect(),
                pairs: body.pairs.into_iter().map(Into::into).collect(),
                last_party: body.last_party,
                last_message: body.last_message,
                handed_over_by: body.handed_over_by.map(Into::into),
            }))
    }

    fn save(&self, mailbox: &SavedMailbox) -> Result<(), StoreError> {
        let SavedMailbox {
            parties,
            messages,
            pairs,
            last_party,
            last_message,
            handed_over_by,
        } = mailbox;
        self.file.save(&BodyDto {
            parties: parties.iter().map(Into::into).collect(),
            messages: messages.iter().map(Into::into).collect(),
            pairs: pairs.iter().map(Into::into).collect(),
            last_party: *last_party,
            last_message: *last_message,
            handed_over_by: handed_over_by.map(Into::into),
        })
    }

    fn file(&self) -> Option<String> {
        Some(self.file.path().display().to_string())
    }

    fn keep_unused(&self) {
        self.file.keep_unused();
    }
}

#[cfg(test)]
mod tests;
