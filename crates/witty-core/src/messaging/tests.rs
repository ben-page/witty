#![allow(clippy::many_single_char_names)] // m is the mailbox, a to c the agents, q a question.

use super::*;
use crate::agent::{AdapterId, AgentSessionId};
use crate::ids::ID_LIMIT;
use crate::model::MAX_DISPLAY_NAME;

mod following;
mod limit;
mod names;
mod notices;
mod reading;
mod saving;
mod sizes;
mod walk;

const NOW: UnixMillis = UnixMillis(1_000_000);

fn term(t: u64) -> TerminalId {
    TerminalId::from(t)
}

fn sid(s: &str) -> AgentSessionId {
    AgentSessionId::new(s).expect("session id")
}

fn claude() -> AdapterId {
    AdapterId::new("claude-code").expect("adapter id")
}

fn process(pid: u32) -> AgentProcess {
    AgentProcess {
        pid,
        start_ticks: 77,
    }
}

/// An agent in terminal `t`: process `pid` and session `session`, each unknown when 0 or empty.
fn seen(t: u64, name: &str, pid: u32, session: &str) -> SeenAgent {
    SeenAgent {
        adapter: claude(),
        agent_name: "Claude Code".into(),
        name: name.into(),
        tab_name: None,
        session: (!session.is_empty()).then(|| sid(session)),
        process: (pid != 0).then(|| process(pid)),
        terminal: term(t),
    }
}

/// `Dashboards` in terminal 1, `Price API` in 2 and `Tags` in 3.
fn three() -> (Mailbox, PartyId, PartyId, PartyId) {
    let mut m = Mailbox::new(6);
    let a = m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    let b = m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW);
    let c = m.agent_seen(seen(3, "Tags", 103, "s-c"), NOW);
    (m, a, b, c)
}

fn send(m: &mut Mailbox, from: PartyId, to: PartyId) -> Result<SendOutcome, SendError> {
    m.send(from, to, "hello".into(), NOW)
}

fn sent(m: &mut Mailbox, from: PartyId, to: PartyId) -> MessageId {
    match send(m, from, to) {
        Ok(SendOutcome::Sent(id)) => id,
        other => panic!("not sent: {other:?}"),
    }
}

fn asked(m: &mut Mailbox, from: PartyId, to: PartyId) -> Question {
    match send(m, from, to) {
        Ok(SendOutcome::Ask(q)) => q,
        other => panic!("not asked: {other:?}"),
    }
}

/// Six messages between the two, all read.
fn six(m: &mut Mailbox, a: PartyId, b: PartyId) {
    for _ in 0..3 {
        sent(m, a, b);
        sent(m, b, a);
    }
    m.read(a);
    m.read(b);
}

fn state(m: &Mailbox, id: MessageId) -> Delivery {
    m.message(id).expect("message").state.clone()
}

fn newest(m: &Mailbox) -> AgentMessage {
    m.messages().last().expect("a message").clone()
}

fn ids(messages: &[AgentMessage]) -> Vec<MessageId> {
    messages.iter().map(|m| m.id).collect()
}

/// What is learned about an agent after an upgrade, in every order.
const ORDERS: [&[(u32, &str)]; 5] = [
    &[(102, "")],
    &[(102, ""), (102, "s-b")],
    &[(102, "s-b")],
    &[(0, "s-b")],
    &[(0, "s-b"), (102, "s-b")],
];
