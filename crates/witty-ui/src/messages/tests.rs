//! The feed as the server's parts build it, and the words for a message's state.

use witty_protocol::{WireName, WireText, WireVec};

use super::*;

fn party(id: u64, name: &str) -> PartyView {
    PartyView {
        id,
        name: WireName::cut(name),
        agent: WireName::cut("Claude Code"),
        term: (id != WITTY).then(|| TerminalId::from(id)),
    }
}

/// Message `id`, from one party to another.
fn message(id: u64, from: PartyView, to: PartyView) -> AgentMessageView {
    AgentMessageView {
        id,
        from,
        to,
        text: WireText::cut(format!("message {id}")),
        at_unix_ms: id * 60_000,
        state: DeliveryView::Read,
    }
}

/// A part of the feed.
fn part(reset: bool, messages: Vec<AgentMessageView>, dropped: Vec<u64>) -> ServerMsg {
    with_pairs(reset, messages, dropped, Vec::new())
}

fn with_pairs(
    reset: bool,
    messages: Vec<AgentMessageView>,
    dropped: Vec<u64>,
    pairs: Vec<PairView>,
) -> ServerMsg {
    ServerMsg::AgentMessages {
        reset,
        messages: WireVec::cut(messages),
        dropped: WireVec::cut(dropped),
        pairs: WireVec::cut(pairs),
        kinds: WireVec::default(),
    }
}

fn ids<'a>(messages: impl Iterator<Item = &'a AgentMessageView>) -> Vec<u64> {
    messages.map(|m| m.id).collect()
}

/// Dashboards (1), Price API (2) and Translation (3): 1 and 2 wrote to each other twice, 2 wrote to 3 between.
fn three() -> MessageFeed {
    let (a, b, c) = (
        party(1, "Dashboards"),
        party(2, "Price API"),
        party(3, "Translation"),
    );
    let mut feed = MessageFeed::default();
    feed.apply(&part(
        true,
        vec![
            message(1, a.clone(), b.clone()),
            message(2, b.clone(), c),
            message(3, b, a),
        ],
        Vec::new(),
    ));
    feed
}

#[test]
fn state_texts() {
    let failed = DeliveryView::Failed;
    let why = WireName::cut("its terminal shows a question");
    for (state, text) in [
        (DeliveryView::NotSent, "Not sent yet"),
        (DeliveryView::Waiting, "Waiting"),
        (DeliveryView::Notified, "Notified"),
        (DeliveryView::Read, "Read"),
        (
            failed(UndeliveredView::Closed),
            "Not delivered: the terminal closed",
        ),
        (
            failed(UndeliveredView::SessionChanged),
            "Not delivered: another session started there",
        ),
        (
            failed(UndeliveredView::Discarded),
            "Not delivered: discarded",
        ),
        (
            failed(UndeliveredView::NotAllowed),
            "Not delivered: the two agents were not allowed to go on",
        ),
        (
            failed(UndeliveredView::AgentExited),
            "Not delivered: one of the two agents exited",
        ),
        (
            failed(UndeliveredView::Unanswered),
            "Not delivered: the question was not answered",
        ),
        (
            failed(UndeliveredView::NotWoken { why }),
            "Not delivered: its terminal shows a question",
        ),
    ] {
        assert_eq!(state_text(&state), text);
    }
}

#[test]
fn a_conversation_joins_both_directions() {
    let feed = three();
    assert_eq!(ids(feed.conversation(1, 2)), [1, 3]);
    assert_eq!(ids(feed.conversation(2, 1)), [1, 3], "in either order");
    assert_eq!(ids(feed.conversation(1, 3)), [0; 0]);
    let list: Vec<(u64, u64, u64)> = feed
        .conversations()
        .iter()
        .map(|c| (c.a.id, c.b.id, c.last.id))
        .collect();
    assert_eq!(list, [(1, 2, 3), (2, 3, 2)], "newest first");
}

#[test]
fn a_terminal_has_what_its_agent_wrote_and_received() {
    let feed = three();
    assert_eq!(ids(feed.of_terminal(TerminalId::from(2))), [1, 2, 3]);
    assert_eq!(ids(feed.of_terminal(TerminalId::from(3))), [2]);
    assert_eq!(ids(feed.of_terminal(TerminalId::from(9))), [0; 0]);
}

#[test]
fn a_reset_replaces_the_feed() {
    let mut feed = three();
    let first = feed.generation();
    let (a, c) = (party(1, "Dashboards"), party(3, "Translation"));
    feed.apply(&part(
        true,
        vec![message(7, a.clone(), c.clone())],
        Vec::new(),
    ));
    // More of the same feed follows in further parts.
    feed.apply(&part(false, vec![message(8, c, a)], Vec::new()));
    assert_eq!(ids(feed.conversation(1, 3)), [7, 8]);
    assert_eq!(ids(feed.conversation(1, 2)), [0; 0]);
    assert!(feed.party(2).is_none());
    assert_ne!(
        feed.generation(),
        first,
        "what a view kept of a text is void"
    );
}

#[test]
fn parts_change_drop_and_replace() {
    let mut feed = three();
    let (a, b) = (party(1, "Dashboards"), party(2, "Price API"));
    let mut read = message(3, b, a);
    read.state = DeliveryView::Notified;
    let stopped = PairView {
        a: 1,
        b: 2,
        stopped: true,
        asking: None,
        without_user: None,
    };
    feed.apply(&with_pairs(false, vec![read], vec![1, 2], vec![stopped]));
    assert_eq!(ids(feed.conversation(1, 2)), [3]);
    let changed = feed.message(3).expect("kept");
    assert_eq!(changed.state, DeliveryView::Notified);
    assert!(feed.party(3).is_none(), "no message names it any more");
    assert_eq!(feed.pair(2, 1), Some(&stopped), "in either order");
    // The next list of pairs replaces the last, and so does that of kinds.
    let mut next = part(false, Vec::new(), Vec::new());
    let kind = KindView {
        name: WireName::cut("Claude Code"),
        on: true,
        ..KindView::default()
    };
    if let ServerMsg::AgentMessages { kinds, .. } = &mut next {
        *kinds = WireVec::cut(vec![kind.clone()]);
    }
    feed.apply(&next);
    assert_eq!(feed.pair(1, 2), None);
    assert_eq!(feed.kinds(), [kind]);
    feed.apply(&part(false, Vec::new(), Vec::new()));
    assert_eq!(feed.kinds(), []);
}

/// Only one message of a renamed agent comes again, and it need not be its newest.
#[test]
fn a_party_has_one_name_everywhere() {
    let mut feed = three();
    let mut renamed = party(2, "Regions map");
    renamed.term = None;
    feed.apply(&part(
        false,
        vec![message(1, party(1, "Dashboards"), renamed.clone())],
        Vec::new(),
    ));
    let names: Vec<&str> = feed
        .conversation(1, 2)
        .chain(feed.conversation(2, 3))
        .flat_map(|m| [&m.from, &m.to])
        .filter(|p| p.id == 2)
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["Regions map"; 3]);
    assert_eq!(feed.party(2), Some(&renamed));
    assert!(
        feed.conversations()
            .iter()
            .all(|c| { [c.a, c.b].iter().all(|p| p.id != 2 || **p == renamed) })
    );
    assert_eq!(
        ids(feed.of_terminal(TerminalId::from(2))),
        [0; 0],
        "its terminal closed"
    );
}

/// Two agents of one name stay two.
#[test]
fn agents_are_told_apart_by_id() {
    let mut feed = MessageFeed::default();
    let (a, b, c) = (party(1, "Map"), party(2, "Map"), party(3, "Tags"));
    feed.apply(&part(
        true,
        vec![message(1, a, c.clone()), message(2, b, c)],
        Vec::new(),
    ));
    assert_eq!(feed.conversations().len(), 2);
    assert_eq!(ids(feed.conversation(2, 3)), [2]);
}

/// Parts of an earlier subscription can arrive after it ended.
#[test]
fn only_a_reset_starts_a_feed() {
    let mut feed = three();
    assert!(feed.is_loaded());
    feed.clear();
    assert!(!feed.is_loaded());
    let (a, b) = (party(1, "Dashboards"), party(2, "Price API"));
    feed.apply(&part(false, vec![message(4, a, b)], Vec::new()));
    assert!(!feed.is_loaded());
    assert_eq!(ids(feed.conversation(1, 2)), [0; 0]);
}
