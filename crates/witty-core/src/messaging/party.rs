//! The agents: who is in which terminal, how one is followed through new processes and sessions, and
//! how it is addressed.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::MAX_DEPARTED;
use super::message::shown_id;
use super::{Delivery, Mailbox, Pair, PairStop, SendError, Sender, Undelivered, pair};
use crate::activation_token::is_format;
use crate::agent::{AdapterId, AgentSessionId};
use crate::ids::TerminalId;
use crate::model::{MAX_DISPLAY_NAME, cut_chars};
use crate::time::UnixMillis;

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
    /// belongs to the same agent.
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
    fn is_open_in(&self, t: TerminalId) -> bool {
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

/// A title as a name: [`clean_line`] without the activity marks before it. Cleaning a name again
/// changes nothing, so a name and what an agent typed for it compare equal.
pub(super) fn clean_name(raw: &str) -> String {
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
    /// The agent that Witty sees in a terminal: call it when one is detected and whenever a name,
    /// process or session changes. Returns the agent's party.
    ///
    /// An agent is followed by its process first, then by its session. So it keeps its mail through a
    /// new session id in the same process, and a session that is opened again, in any terminal, finds
    /// its mail. Its process and session can become known one by one and in any order. When one of
    /// them shows that the agent has a party already, the two become one under the older id, with the
    /// messages, open questions, higher count and any stop of both. A session that also runs in
    /// another terminal has a party for each, until only one is left.
    ///
    /// Any other agent is a new party. The mail of the terminal's earlier one stays unread until the
    /// new agent's session is known, and fails if it is a different session.
    pub fn agent_seen(&mut self, seen: SeenAgent, now: UnixMillis) -> PartyId {
        let t = seen.terminal;
        let current = self.current(&seen);
        // What a detail that isn't known this time falls back to.
        let known = current.and_then(|p| self.party(p));
        let session = seen.session.clone().or_else(|| {
            known
                .filter(|p| p.adapter == seen.adapter)
                .and_then(|p| p.session.clone())
        });
        let returning = self.returning(&seen.adapter, session.as_ref(), t, current);
        let process = seen
            .process
            .or_else(|| known.and_then(|p| p.process))
            .or_else(|| returning.iter().find_map(|p| self.party(*p)?.process));
        let ended: Vec<PartyId> = returning
            .iter()
            .copied()
            .filter(|p| {
                self.parties.get(p).is_some_and(|e| {
                    let only_unknown = e.is_open_in(t) && e.party.process.is_none();
                    e.party.process != process && !only_unknown
                })
            })
            .collect();
        for p in ended {
            self.process_ended(p);
        }
        let same: BTreeSet<PartyId> = current
            .into_iter()
            .chain(self.unidentified(&seen, session.as_ref()))
            .chain(returning)
            .collect();
        let enabled = self
            .parties
            .values()
            .map(|e| &e.party)
            .filter(|p| same.contains(&p.id) || (current.is_none() && p.terminal == Some(t)))
            .all(|p| p.enabled);

        let agent_name = clean_line(&seen.agent_name, MAX_DISPLAY_NAME);
        let mut name = clean_name(&seen.name);
        if name.is_empty() {
            name.clone_from(&agent_name);
        }
        let id = same
            .first()
            .copied()
            .unwrap_or_else(|| self.party_ids.next());
        self.open_as(
            &same,
            Party {
                id,
                adapter: seen.adapter,
                agent_name,
                name,
                tab_name: clean_tab_name(seen.tab_name.as_deref()),
                session,
                process,
                terminal: Some(t),
                enabled,
            },
        );
        self.replace_others_in(t, id, now);
        self.tidy();
        id
    }

    /// Makes the parties in `same` one: `party`, which is open.
    fn open_as(&mut self, same: &BTreeSet<PartyId>, party: Party) {
        for old in same.iter().filter(|p| **p != party.id) {
            self.join(*old, party.id);
        }
        let presence = Presence::Open;
        self.parties.insert(party.id, Entry { party, presence });
    }

    /// The process that `p` ran in is gone, though its session goes on in another: a notice went with
    /// it, and so did the dialog of a question.
    fn process_ended(&mut self, p: PartyId) {
        self.announce_again(p);
        self.end_questions(&Undelivered::UserStopped, |from, _| from == p);
    }

    /// The party that is certainly the agent seen: the one with its process, else the one open in its
    /// terminal when a process is unknown and nothing tells the two apart.
    fn current(&self, seen: &SeenAgent) -> Option<PartyId> {
        let by_process = seen
            .process
            .and_then(|p| self.parties.values().find(|e| e.party.process == Some(p)));
        by_process
            .or_else(|| {
                self.parties.values().find(|e| {
                    e.is_open_in(seen.terminal)
                        && e.party.adapter == seen.adapter
                        && (e.party.process.is_none() || seen.process.is_none())
                        && (e.party.session.is_none()
                            || seen.session.is_none()
                            || e.party.session == seen.session)
                })
            })
            .map(|e| e.party.id)
    }

    /// The party opened in the terminal before the process of the agent seen was known, unless its
    /// session is a different one: the same agent.
    fn unidentified(&self, seen: &SeenAgent, session: Option<&AgentSessionId>) -> Option<PartyId> {
        seen.process?;
        self.parties
            .values()
            .filter(|e| e.is_open_in(seen.terminal))
            .map(|e| &e.party)
            .find(|p| {
                p.adapter == seen.adapter
                    && p.process.is_none()
                    && (p.session.is_none() || p.session.as_ref() == session)
            })
            .map(|p| p.id)
    }

    /// The parties with this session, other than `current`, that are not open in another terminal,
    /// oldest first.
    fn returning(
        &self,
        adapter: &AdapterId,
        session: Option<&AgentSessionId>,
        t: TerminalId,
        current: Option<PartyId>,
    ) -> Vec<PartyId> {
        let Some(session) = session else {
            return Vec::new();
        };
        self.parties
            .values()
            .filter(|e| e.presence != Presence::Open || e.party.terminal == Some(t))
            .map(|e| &e.party)
            .filter(|p| p.adapter == *adapter && p.session.as_ref() == Some(session))
            .map(|p| p.id)
            .filter(|p| Some(*p) != current)
            .collect()
    }

    /// Party `id` is now the agent in terminal `t`: the others there have exited, and those of
    /// another session lose the terminal and their unread mail.
    fn replace_others_in(&mut self, t: TerminalId, id: PartyId, now: UnixMillis) {
        let session_known = self.party(id).is_some_and(|p| p.session.is_some());
        let mut lost = Vec::new();
        for e in self.parties.values_mut() {
            if e.party.id == id || e.party.terminal != Some(t) {
                continue;
            }
            e.presence = Presence::Away;
            if session_known {
                // One of the same session would have been joined.
                e.presence = Presence::Closed;
                e.party.terminal = None;
                lost.push(e.party.id);
            }
        }
        self.fail_closed(&lost, &Undelivered::SessionChanged, now);
    }

    /// The agent in terminal `t` exited. Its mail waits for the same process or session, or goes to
    /// the one other terminal where the session runs. A question it asked ends as if withdrawn, so
    /// [`answer`](Self::answer) no longer knows it.
    pub fn agent_left(&mut self, t: TerminalId) {
        for e in self.parties.values_mut().filter(|e| e.is_open_in(t)) {
            e.presence = Presence::Away;
        }
        self.tidy();
    }

    /// Terminal `t` closed: unread mail of the agents that were in it fails, and its senders are told,
    /// unless the session runs in one other terminal, which then takes the mail.
    /// Call it for every terminal that closes, with or without an agent.
    pub fn terminal_closed(&mut self, t: TerminalId, now: UnixMillis) {
        self.last_keys.remove(&t);
        let mut closed = Vec::new();
        for e in self.parties.values_mut() {
            if e.party.terminal == Some(t) {
                e.presence = Presence::Closed;
                e.party.terminal = None;
                e.party.process = None;
                closed.push(e.party.id);
            }
        }
        self.fail_closed(&closed, &Undelivered::Closed, now);
        self.tidy();
    }

    /// Fails what is unread by, or held for a question of, the parties in `closed`.
    fn fail_closed(&mut self, closed: &[PartyId], why: &Undelivered, now: UnixMillis) {
        self.end_questions(why, |from, _| closed.contains(&from));
        self.join_twins();
        for &p in closed {
            // One that is open again has become one with its twin, under this id.
            if !self.is_open(p) {
                self.fail_mail(p, why, now, Delivery::is_unread);
            }
        }
    }

    /// Joins each party that is not open to the one that is open with the same session, if there is
    /// exactly one.
    pub(super) fn join_twins(&mut self) {
        while let Some((gone, mut party)) = self.twin() {
            if self.party(gone).is_some_and(|p| p.process != party.process) {
                self.process_ended(gone);
            }
            let same = BTreeSet::from([gone, party.id]);
            party.id = party.id.min(gone);
            self.open_as(&same, party);
        }
    }

    /// A party that is not open, and the only open one with its session.
    fn twin(&self) -> Option<(PartyId, Party)> {
        self.parties
            .values()
            .filter(|e| e.presence != Presence::Open)
            .find_map(|e| {
                let session = e.party.session.as_ref()?;
                let twin = self.party_of_session(&e.party.adapter, session).ok()?;
                Some((e.party.id, twin.clone()))
            })
    }

    /// Checks the restored agents against the terminals that still run. Call it once after
    /// [`restore`](Self::restore), before anything else.
    ///
    /// An agent whose terminal is not `live` loses its terminal and its process: a cold start can
    /// issue the terminal's id again, and after a reboot the process's id and start time too. Its mail
    /// waits for its session and is announced again.
    pub fn keep_terminals(&mut self, live: impl Fn(TerminalId) -> bool) {
        let mut waiting = Vec::new();
        for e in self.parties.values_mut() {
            if !e.party.terminal.is_some_and(&live) {
                e.party.terminal = None;
                e.party.process = None;
                if e.presence == Presence::Open {
                    e.presence = Presence::Away;
                }
                waiting.push(e.party.id);
            }
        }
        for p in waiting {
            self.announce_again(p);
        }
        self.tidy();
    }

    /// Makes the notified mail of `p` wait for a notice again.
    pub(super) fn announce_again(&mut self, p: PartyId) {
        for m in &mut self.messages {
            if m.to == p && m.state == Delivery::Notified {
                m.state = Delivery::Waiting;
                self.changed.insert(m.id);
            }
        }
    }

    /// Makes party `old` part of party `new`.
    fn join(&mut self, old: PartyId, new: PartyId) {
        for m in &mut self.messages {
            if m.from == Sender::Agent(old) {
                m.from = Sender::Agent(new);
                self.changed.insert(m.id);
            }
            if m.to == old {
                m.to = new;
                self.changed.insert(m.id);
            }
        }
        for mut pair in std::mem::take(&mut self.pairs).into_values() {
            if pair.stopped == Some(PairStop::Asked(old)) {
                pair.stopped = Some(PairStop::Asked(new));
            }
            let renamed = |p| if p == old { new } else { p };
            self.put_pair(Pair {
                a: renamed(pair.a),
                b: renamed(pair.b),
                ..pair
            });
        }
        self.end_questions(&Undelivered::UserStopped, |from, to| from == to);
        self.end_repeated_questions();
        self.parties.remove(&old);
    }

    /// Adds `pair` to what is known of its two agents. A pair of one agent is nothing.
    pub(super) fn put_pair(&mut self, pair: Pair) {
        if pair.a != pair.b {
            self.pairs
                .entry(pair::key(pair.a, pair.b))
                .or_insert_with(|| Pair::new(pair.a, pair.b))
                .absorb(&pair);
        }
    }

    /// Drops the parties and pairs that nothing needs. A party that is not open stays while a message
    /// in `named` names it, while it is the last agent of its terminal, or while it could come back to
    /// a pair the user stopped.
    pub(super) fn drop_unneeded(&mut self, named: &HashSet<PartyId>) {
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
        let mut stops: BTreeMap<PartyId, usize> = BTreeMap::new();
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
