//! How an agent is followed: through new processes, new sessions and other terminals, and what becomes
//! of its mail when it goes.

use std::collections::BTreeSet;

use super::party::{Entry, Presence, clean_line, clean_name, clean_tab_name};
use super::{
    AgentProcess, Delivery, Mailbox, Pair, PairStop, Party, PartyId, SeenAgent, Sender,
    Undelivered, pair,
};
use crate::agent::{AdapterId, AgentSessionId};
use crate::ids::TerminalId;
use crate::model::MAX_DISPLAY_NAME;
use crate::time::UnixMillis;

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
    /// An agent that shows no session, as for a moment in a rename, keeps the one it showed last. It does not when
    /// another terminal's agent shows that one, before or after a restart of the server: then its mail stays its own,
    /// and waits for the session it shows next.
    ///
    /// Any other agent is a new party. The mail of the terminal's earlier one stays unread until the
    /// new agent's session is known, and fails if it is a different session.
    pub fn agent_seen(&mut self, seen: SeenAgent, now: UnixMillis) -> PartyId {
        let t = seen.terminal;
        let current = self.current(&seen);
        if let Some(shown) = &seen.session {
            self.take_from_rememberers(&seen.adapter, shown, t, current);
        }
        // What a detail that isn't known this time falls back to.
        let known = current.and_then(|p| self.party(p));
        let last = known
            .filter(|p| p.adapter == seen.adapter)
            .and_then(|p| p.session.clone());
        let had_one = last.is_some();
        let kept = last.filter(|s| !self.is_shown_by_another(&seen.adapter, s, current));
        let session_remembered = seen.session.is_none() && kept.is_some();
        let forgotten = seen.session.is_none() && had_one && kept.is_none();
        let session = seen.session.clone().or(kept);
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
        // Their session runs here now, so the process they had elsewhere has ended.
        let moved: Vec<(PartyId, Option<AgentProcess>)> = returning
            .iter()
            .filter_map(|p| Some((*p, self.party(*p)?.process)))
            .collect();
        self.close_dialogs(|d| d.terminal != t && moved.contains(&(d.from, d.process)));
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
                session_remembered,
                process,
                terminal: Some(t),
                enabled,
            },
        );
        if forgotten {
            self.announce_again(id);
        }
        self.replace_others_in(t, id, now);
        self.claim_dialogs(t, id, seen.process);
        self.ask_first(id);
        self.tidy();
        id
    }

    /// The agent in terminal `t`, whose party is `current` if it has one, shows `session`: those in other terminals that
    /// only remember it have none until they show their own. A notice they had went to that session.
    fn take_from_rememberers(
        &mut self,
        adapter: &AdapterId,
        session: &AgentSessionId,
        t: TerminalId,
        current: Option<PartyId>,
    ) {
        let mut forgot = Vec::new();
        for p in self.parties.values_mut().map(|e| &mut e.party) {
            if p.session_remembered
                && p.adapter == *adapter
                && p.session.as_ref() == Some(session)
                && p.terminal != Some(t)
                && Some(p.id) != current
            {
                p.session = None;
                p.session_remembered = false;
                forgot.push(p.id);
            }
        }
        for p in forgot {
            self.announce_again(p);
        }
    }

    /// Whether an open agent other than `current` shows `session`.
    fn is_shown_by_another(
        &self,
        adapter: &AdapterId,
        session: &AgentSessionId,
        current: Option<PartyId>,
    ) -> bool {
        self.open_parties().any(|p| {
            Some(p.id) != current
                && !p.session_remembered
                && p.adapter == *adapter
                && p.session.as_ref() == Some(session)
        })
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
    /// it, and no one waits for its held message.
    fn process_ended(&mut self, p: PartyId) {
        self.announce_again(p);
        self.fail_held(&Undelivered::AgentExited, |from, _| from == p);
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
                e.party.session_remembered = false;
                lost.push(e.party.id);
            }
        }
        self.fail_closed(&lost, &Undelivered::SessionChanged, now);
    }

    /// The agent in terminal `t` exited. Its mail waits for the same process or session, or goes to
    /// the one other terminal where the session runs. A message held for a question of it fails, but
    /// the dialog may still be on screen, so [`answer`](Self::answer) still knows the question.
    pub fn agent_left(&mut self, t: TerminalId) {
        let there = |e: &&mut Entry| e.party.terminal == Some(t);
        for e in self.parties.values_mut().filter(there) {
            // It will show no other session, so its mail is for the agent that shows this one next.
            e.party.session_remembered = false;
        }
        self.agent_hidden(t);
    }

    /// The agent in terminal `t` is not followed any more, though it may still run. Its mail waits as after
    /// [`agent_left`](Self::agent_left), but a session it only remembers does not take the mail to another terminal.
    pub fn agent_hidden(&mut self, t: TerminalId) {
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
                e.party.session_remembered = false;
                closed.push(e.party.id);
            }
        }
        self.fail_closed(&closed, &Undelivered::Closed, now);
        self.close_dialogs(|d| d.terminal == t);
        self.tidy();
    }

    /// Fails what is unread by, or held for a question of, the parties in `closed`.
    fn fail_closed(&mut self, closed: &[PartyId], why: &Undelivered, now: UnixMillis) {
        self.fail_held(why, |from, _| closed.contains(&from));
        self.join_twins();
        for &p in closed {
            // One that is open again has become one with its twin, under this id.
            if !self.is_open(p) {
                self.fail_mail(p, why, now, |m| m.state.is_unread());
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
        // Far more parties are kept than are open, and this runs on every change.
        let open: Vec<&Party> = self
            .open_parties()
            .filter(|p| p.session.is_some())
            .collect();
        self.parties
            .values()
            .filter(|e| e.presence != Presence::Open)
            .find_map(|e| {
                let gone = &e.party;
                let mut twins = open
                    .iter()
                    .filter(|p| p.session == gone.session && p.adapter == gone.adapter);
                match (twins.next(), twins.next()) {
                    (Some(twin), None) => Some((gone.id, (*twin).clone())),
                    _ => None,
                }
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
                e.party.session_remembered = false;
                if e.presence == Presence::Open {
                    e.presence = Presence::Away;
                }
                waiting.push(e.party.id);
            }
        }
        for p in waiting {
            self.announce_again(p);
        }
        self.close_dialogs(|d| !live(d.terminal));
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
        for d in &mut self.dialogs {
            for p in [&mut d.from, &mut d.to] {
                if *p == old {
                    *p = new;
                }
            }
        }
        self.fail_held(&Undelivered::Unanswered, |from, to| from == to);
        self.fail_repeated();
        self.parties.remove(&old);
        if let Some(seen) = &mut self.asks_first
            && seen.remove(&old)
        {
            seen.insert(new);
        }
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
}
