//! The agents: who is in which terminal, and how each is named and addressed.

use super::message::shown_id;
use super::{Mailbox, SendError};
use crate::activation_token::is_format;
use crate::agent::{AdapterId, AgentSessionId};
use crate::ids::TerminalId;
use crate::model::{MAX_DISPLAY_NAME, cut_chars};

shown_id!(
    /// Identifies a [`Party`]; shown and parsed as `a12`.
    PartyId,
    "a",
    SendError::UnknownAgent
);

/// An agent's process. The start time tells a reused pid apart until the machine restarts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AgentProcess {
    /// Process id.
    pub pid: u32,
    /// Start time in clock ticks.
    pub start_ticks: u64,
}

/// One agent that sends and receives messages, open or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Party {
    /// Its id.
    pub id: PartyId,
    /// The adapter that recognised it.
    pub adapter: AdapterId,
    /// The agent program's name, like `Claude Code`: one line.
    pub agent_name: String,
    /// The name others know it by: one line of at most [`MAX_DISPLAY_NAME`] characters with no
    /// control characters and no leading activity mark. Usually an agent wrote it, so it is never to
    /// be trusted, and it can repeat.
    pub name: String,
    /// The name of its tab where the user renamed it: a second name, cleaned as `name` is.
    pub tab_name: Option<String>,
    /// Its session, once known.
    pub session: Option<AgentSessionId>,
    /// It runs without showing a session, and `session` is the one it showed last. Another terminal's agent that
    /// shows that one has it alone.
    pub session_remembered: bool,
    /// Its process, or its last one, once known.
    pub process: Option<AgentProcess>,
    /// The terminal it runs in or exited in; `None` once that closed or another session took it.
    pub terminal: Option<TerminalId>,
    /// Whether the user lets it exchange messages.
    pub enabled: bool,
}

/// An agent as Witty sees it in a terminal now: [`Party`]'s fields but its id and `enabled`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenAgent {
    /// The adapter that recognised it.
    pub adapter: AdapterId,
    /// The agent program's name.
    pub agent_name: String,
    /// Its title, as it is.
    pub name: String,
    /// The name the user gave its tab, if the tab holds no other terminal.
    pub tab_name: Option<String>,
    /// Its session, if known.
    pub session: Option<AgentSessionId>,
    /// Its process, if known. Give it whenever it is: only the process proves that a new session id
    /// belongs to the same agent. The caller reports the process no later than the session.
    pub process: Option<AgentProcess>,
    /// Its terminal.
    pub terminal: TerminalId,
}

/// Where an agent is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Presence {
    /// Running in its terminal, and addressable.
    Open,
    /// It exited or the server restarted; its mail waits.
    Away,
    /// Its terminal closed or went to another session. The same session can still come back, but
    /// holds no unread mail and is told nothing until then.
    Closed,
}

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) party: Party,
    pub(super) presence: Presence,
}

impl Entry {
    pub(super) fn is_open_in(&self, t: TerminalId) -> bool {
        self.presence == Presence::Open && self.party.terminal == Some(t)
    }
}

/// `raw` as one line of at most `max` characters: white space and control characters become single
/// spaces, and invisible format characters (zero-width, bidirectional) are left out.
pub(super) fn clean_line(raw: &str, max: usize) -> String {
    let spaced: String = raw
        .chars()
        .filter(|&c| !is_format(c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    cut_chars(&line, max).trim_end().to_owned()
}

/// The marks agents put before their title to show activity.
fn is_activity_mark(c: char) -> bool {
    matches!(
        c,
        '·' | '✢' | '✳' | '✶' | '✻' | '✽' | '\u{2800}'..='\u{28ff}'
    )
}

/// A title as the [`name`](Party::name) of an agent: one line of at most [`MAX_DISPLAY_NAME`] characters, without
/// control characters and the activity marks before it. Cleaning a name again
/// changes nothing, so a name and what an agent typed for it compare equal.
#[must_use]
pub fn clean_name(raw: &str) -> String {
    let line = clean_line(raw, usize::MAX);
    let mut name = line.as_str();
    while let Some(rest) = name.strip_prefix(is_activity_mark) {
        let rest = rest.strip_prefix('\u{fe0f}').unwrap_or(rest);
        if !rest.is_empty() && !rest.starts_with(' ') {
            break;
        }
        name = rest.trim_start();
    }
    cut_chars(name, MAX_DISPLAY_NAME).trim_end().to_owned()
}

/// A tab's name as a second name; `None` if nothing is left of it.
pub(super) fn clean_tab_name(raw: Option<&str>) -> Option<String> {
    raw.map(clean_name).filter(|n| !n.is_empty())
}

impl Mailbox {
    /// The agent running in terminal `t`.
    #[must_use]
    pub fn party_at(&self, t: TerminalId) -> Option<&Party> {
        self.open_parties().find(|p| p.terminal == Some(t))
    }

    /// The party `id`, open or not.
    #[must_use]
    pub fn party(&self, id: PartyId) -> Option<&Party> {
        self.parties.get(&id).map(|e| &e.party)
    }

    /// The agents running now, those turned off included, oldest first.
    pub fn open_parties(&self) -> impl Iterator<Item = &Party> {
        self.parties
            .values()
            .filter(|e| e.presence == Presence::Open)
            .map(|e| &e.party)
    }

    pub(super) fn is_open(&self, p: PartyId) -> bool {
        self.parties
            .get(&p)
            .is_some_and(|e| e.presence == Presence::Open)
    }

    /// The running agent with session `s`.
    ///
    /// # Errors
    /// `UnknownAgent` if there is none, `Ambiguous` if the session runs in more than one terminal.
    pub fn party_of_session(&self, a: &AdapterId, s: &AgentSessionId) -> Result<&Party, SendError> {
        let found: Vec<&Party> = self
            .open_parties()
            .filter(|p| p.adapter == *a && p.session.as_ref() == Some(s))
            .collect();
        only(&found)
    }

    /// The agent that `from` means by `to`: an id, or another agent's exact title or tab name, with or
    /// without its activity mark. Text in the form of an id is never a name, so no agent can take over the id of
    /// one that has gone.
    ///
    /// Only running agents are found. One that exited or closed is `UnknownAgent`, though its mail may
    /// still wait for it and a reply to it is [`SendError::SenderGone`].
    ///
    /// # Errors
    /// `UnknownAgent`, `ToSelf`, `Ambiguous` with the candidates, or `TurnedOff` if only agents that
    /// are turned off fit.
    pub fn resolve(&self, from: PartyId, to: &str) -> Result<PartyId, SendError> {
        let by_id = to.trim().parse::<PartyId>().ok();
        let name = clean_name(to);
        let fits = |p: &&Party| match by_id {
            Some(id) => p.id == id,
            None => !name.is_empty() && (p.name == name || p.tab_name.as_ref() == Some(&name)),
        };
        let (own, others): (Vec<&Party>, Vec<&Party>) =
            self.open_parties().filter(fits).partition(|p| p.id == from);
        let (on, off): (Vec<&Party>, Vec<&Party>) = others.into_iter().partition(|p| p.enabled);
        if !on.is_empty() {
            only(&on).map(|p| p.id)
        } else if !off.is_empty() {
            Err(SendError::TurnedOff)
        } else if !own.is_empty() {
            Err(SendError::ToSelf)
        } else {
            Err(SendError::UnknownAgent)
        }
    }

    /// Turns messages on or off for party `p` and the others of its terminal: the choice is the
    /// terminal's, so the next agent there inherits it. Mail already sent stays readable.
    pub fn set_enabled(&mut self, p: PartyId, on: bool) {
        let terminal = self.party(p).and_then(|p| p.terminal);
        for e in self.parties.values_mut() {
            if e.party.id == p || (terminal.is_some() && e.party.terminal == terminal) {
                e.party.enabled = on;
            }
        }
    }
}

/// The one party in `found`.
fn only<'a>(found: &[&'a Party]) -> Result<&'a Party, SendError> {
    match found {
        [] => Err(SendError::UnknownAgent),
        [one] => Ok(one),
        _ => Err(SendError::Ambiguous(found.iter().map(|p| p.id).collect())),
    }
}
