#![allow(clippy::many_single_char_names)] // m is the mailbox, a to c the agents, q a question.

use super::*;
use crate::agent::{AdapterId, AgentSessionId};
use crate::ids::ID_LIMIT;
use crate::model::MAX_DISPLAY_NAME;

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

/// `Encounters` in terminal 1, `Level map` in 2 and `Loot` in 3.
fn three() -> (Mailbox, PartyId, PartyId, PartyId) {
    let mut m = Mailbox::new(6);
    let a = m.agent_seen(seen(1, "Encounters", 101, "s-a"), NOW);
    let b = m.agent_seen(seen(2, "Level map", 102, "s-b"), NOW);
    let c = m.agent_seen(seen(3, "Loot", 103, "s-c"), NOW);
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

// The limit.

#[test]
fn the_seventh_message_asks() {
    let (mut m, a, b, _) = three();
    for i in 0..6 {
        let (from, to) = if i % 2 == 0 { (a, b) } else { (b, a) };
        sent(&mut m, from, to);
    }
    let q = asked(&mut m, a, b);
    assert_eq!((q.from, q.to, q.text.as_str()), (a, b, "hello"));
    assert_eq!(newest(&m).state, Delivery::NotSent);
    assert_eq!(m.questions().collect::<Vec<_>>(), [q]);
    assert_eq!(m.read(b).len(), 3, "the held message is not among them");
}

#[test]
fn continue_sends_and_restarts_the_count() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    let later = UnixMillis(NOW.0 + 60_000);
    let id = m.answer(q.id, Answer::Continue, later).unwrap().unwrap();
    assert_eq!(state(&m, id), Delivery::Waiting);
    assert_eq!(m.message(id).unwrap().at, later, "sent when allowed");
    for _ in 0..5 {
        sent(&mut m, b, a);
    }
    asked(&mut m, b, a);
}

#[test]
fn enter_on_no_does_not_lift_the_pause() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    let held = newest(&m).id;
    m.user_typed(term(1), true, NOW);
    assert_eq!(m.answer(q.id, Answer::Stop, NOW), Ok(None));
    assert_eq!(
        state(&m, held),
        Delivery::Failed(Undelivered::UserStopped),
        "nothing was sent"
    );
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
    assert_eq!(send(&mut m, b, a), Err(SendError::PairStopped));
    m.user_typed(term(1), true, NOW);
    sent(&mut m, a, b);
}

#[test]
fn enter_on_a_dialog_lifts_no_other_stop_of_that_agent() {
    let (mut m, a, b, c) = three();
    six(&mut m, a, b);
    six(&mut m, a, c);
    let q = asked(&mut m, a, c);
    m.answer(q.id, Answer::Stop, NOW).unwrap();
    let q = asked(&mut m, a, b);
    m.user_typed(term(1), true, NOW);
    m.answer(q.id, Answer::Stop, NOW).unwrap();
    assert_eq!(send(&mut m, a, c), Err(SendError::PairStopped));
}

#[test]
fn enter_in_the_receiver_resets_the_count_but_not_a_stop() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    m.user_typed(term(2), true, NOW);
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    m.answer(q.id, Answer::Stop, NOW).unwrap();
    m.user_typed(term(2), true, NOW);
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
}

#[test]
fn only_enter_resets_the_count() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    m.user_typed(term(1), false, NOW);
    asked(&mut m, a, b);
}

#[test]
fn enter_in_a_shell_the_agent_left_changes_nothing() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    m.answer(q.id, Answer::Stop, NOW).unwrap();
    m.agent_left(term(1));
    m.user_typed(term(1), true, NOW);
    m.agent_seen(seen(1, "Encounters", 101, "s-a"), NOW);
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
}

#[test]
fn a_withdrawn_question_asks_again() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    let held = newest(&m).id;
    assert_eq!(m.answer(q.id, Answer::Withdrawn, NOW), Ok(None));
    assert_eq!(state(&m, held), Delivery::Failed(Undelivered::UserStopped));
    let again = asked(&mut m, a, b);
    assert_ne!(again.id, q.id);
    assert_eq!(
        m.answer(q.id, Answer::Continue, NOW),
        Err(SendError::UnknownMessage),
        "a question is answered once"
    );
}

#[test]
fn a_second_send_while_asking_is_refused() {
    let (mut m, a, b, c) = three();
    six(&mut m, a, b);
    asked(&mut m, a, b);
    assert_eq!(send(&mut m, a, b), Err(SendError::AlreadyAsking));
    assert_eq!(send(&mut m, b, a), Err(SendError::AlreadyAsking));
    sent(&mut m, a, c);
}

#[test]
fn a_ring_of_three_stops() {
    let (mut m, a, b, c) = three();
    for _ in 0..6 {
        for (from, to) in [(a, b), (b, c), (c, a)] {
            sent(&mut m, from, to);
            m.read(to);
        }
    }
    for (from, to) in [(a, b), (b, c), (c, a)] {
        asked(&mut m, from, to);
    }
}

#[test]
fn a_stop_from_the_view_is_lifted_only_there() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.set_pair_stopped(b, a, true);
    for t in [1, 2] {
        m.user_typed(term(t), true, NOW);
    }
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
    m.set_pair_stopped(a, b, false);
    m.read(b);
    six(&mut m, a, b);
    asked(&mut m, a, b);
}

#[test]
fn allowing_a_pair_that_is_not_stopped_keeps_its_count() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    m.set_pair_stopped(a, b, false);
    asked(&mut m, a, b);
}

#[test]
fn a_new_limit_applies_to_the_next_message() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.set_pause_after(1);
    let q = asked(&mut m, a, b);
    m.answer(q.id, Answer::Continue, NOW).unwrap().unwrap();
    let q = asked(&mut m, a, b);
    m.set_pause_after(50);
    m.answer(q.id, Answer::Withdrawn, NOW).unwrap();
    sent(&mut m, a, b);
}

#[test]
fn continue_after_the_receiver_closed_says_so() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    let held = newest(&m).id;
    m.terminal_closed(term(2), NOW);
    assert_eq!(
        m.answer(q.id, Answer::Continue, NOW),
        Err(SendError::UnknownAgent)
    );
    assert_eq!(state(&m, held), Delivery::Failed(Undelivered::Closed));
}

#[test]
fn a_question_ends_with_its_senders_terminal() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    asked(&mut m, a, b);
    let held = newest(&m).id;
    m.terminal_closed(term(1), NOW);
    assert_eq!(state(&m, held), Delivery::Failed(Undelivered::Closed));
    assert_eq!(m.questions().count(), 0);
}

#[test]
fn a_question_ends_when_its_sender_exits_or_is_replaced() {
    type Step = fn(&mut Mailbox);
    let exits: [(&str, Step); 4] = [
        ("exits", |m| m.agent_left(term(1))),
        ("a new process of the same session", |m| {
            m.agent_seen(seen(1, "Encounters", 301, "s-a"), NOW);
        }),
        ("a new process, session unknown", |m| {
            m.agent_seen(seen(1, "Encounters", 301, ""), NOW);
        }),
        ("the server's terminals are checked", |m| {
            m.keep_terminals(|_| false);
        }),
    ];
    for (label, exit) in exits {
        let (mut m, a, b, _) = three();
        six(&mut m, a, b);
        let q = asked(&mut m, a, b);
        let held = newest(&m).id;
        exit(&mut m);
        assert_eq!(m.questions().count(), 0, "{label}");
        assert_eq!(
            state(&m, held),
            Delivery::Failed(Undelivered::UserStopped),
            "{label}"
        );
        assert_eq!(
            m.answer(q.id, Answer::Continue, NOW),
            Err(SendError::UnknownMessage)
        );
        // Back again: Enter counts, and nobody is told that the user is being asked.
        assert_eq!(m.agent_seen(seen(1, "Encounters", 301, "s-a"), NOW), a);
        assert_eq!(m.agent_seen(seen(2, "Level map", 102, "s-b"), NOW), b);
        m.user_typed(term(1), true, NOW);
        assert_eq!(m.pairs().count(), 0, "{label}");
        sent(&mut m, b, a);
        sent(&mut m, a, b);
    }
}

#[test]
fn a_process_learned_while_asking_keeps_the_question() {
    let (mut m, a, ..) = three();
    let p = m.agent_seen(seen(5, "Five", 0, "s-5"), NOW);
    six(&mut m, p, a);
    let q = asked(&mut m, p, a);
    assert_eq!(m.agent_seen(seen(5, "Five", 105, "s-5"), NOW), p);
    assert!(m.answer(q.id, Answer::Continue, NOW).unwrap().is_some());

    // After an upgrade, in a new session: the process shows that it is an agent known before.
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    let mut m = Mailbox::restore(m.saved(), 6);
    m.keep_terminals(|_| true);
    m.agent_seen(seen(1, "Encounters", 101, "s-a"), NOW);
    let new = m.agent_seen(seen(2, "Level map", 0, "s-new"), NOW);
    m.read(a);
    six(&mut m, new, a);
    let q = asked(&mut m, new, a);
    assert_eq!(m.agent_seen(seen(2, "Level map", 102, "s-new"), NOW), b);
    assert!(m.answer(q.id, Answer::Continue, NOW).unwrap().is_some());
}

#[test]
fn a_join_leaves_one_question_for_a_pair() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let first = asked(&mut m, a, b);
    m.agent_left(term(2));
    let new = m.agent_seen(seen(2, "Claude", 202, ""), NOW);
    six(&mut m, a, new);
    let second = asked(&mut m, a, new);
    let held = newest(&m).id;
    assert_eq!(m.agent_seen(seen(2, "Level map", 202, "s-b"), NOW), b);
    let open: Vec<_> = m.questions().map(|q| (q.id, q.from, q.to)).collect();
    assert_eq!(open, [(first.id, a, b)]);
    assert_ne!(first.id, second.id);
    assert_eq!(state(&m, held), Delivery::Failed(Undelivered::UserStopped));
}

#[test]
fn continue_does_not_lift_a_stop_from_the_view() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    let held = newest(&m).id;
    m.set_pair_stopped(a, b, true);
    assert_eq!(
        m.answer(q.id, Answer::Continue, NOW),
        Err(SendError::PairStopped)
    );
    assert_eq!(state(&m, held), Delivery::Failed(Undelivered::UserStopped));
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
}

// Names and ids.

#[test]
fn ids_are_shown_and_parsed() {
    assert_eq!(PartyId::from(12).to_string(), "a12");
    assert_eq!(MessageId::from(34).to_string(), "m34");
    assert_eq!("a12".parse(), Ok(PartyId::from(12)));
    assert_eq!("m34".parse(), Ok(MessageId::from(34)));
    for bad in [
        "",
        "a",
        "12",
        "A12",
        "m12",
        "a+1",
        "a-1",
        "a 1",
        "a01",
        "a0",
        "a1 ",
        "a1.0",
        "aé",
        "a99999999999999999999",
    ] {
        assert_eq!(
            bad.parse::<PartyId>(),
            Err(SendError::UnknownAgent),
            "{bad:?}"
        );
    }
    assert_eq!("a34".parse::<MessageId>(), Err(SendError::UnknownMessage));
}

#[test]
fn names_that_repeat_are_refused_with_candidates() {
    let (mut m, a, b, c) = three();
    m.agent_seen(seen(3, "Level map", 103, "s-c"), NOW);
    let refused = m.resolve(a, "Level map");
    assert_eq!(refused, Err(SendError::Ambiguous(vec![b, c])));
    assert_eq!(
        refused.unwrap_err().to_string(),
        "More than one open agent matches: a2, a3. Use one of these ids."
    );
    assert_eq!(m.resolve(b, "Level map"), Ok(c), "never the caller itself");
}

#[test]
fn an_id_wins_over_a_name() {
    let (mut m, a, b, c) = three();
    m.agent_seen(seen(3, &b.to_string(), 103, "s-c"), NOW);
    assert_eq!(m.resolve(a, &b.to_string()), Ok(b));
    // Text in an id's form is never a name, so no agent can pass itself off under an id that has gone.
    m.agent_seen(seen(3, "a99", 103, "s-c"), NOW);
    assert_eq!(m.resolve(a, "a99"), Err(SendError::UnknownAgent));
    assert_eq!(m.resolve(a, &format!(" {c}\n")), Ok(c));
}

#[test]
fn a_name_matches_without_its_status_glyph() {
    let (mut m, a, b, _) = three();
    for title in [
        "✳ Level map",
        "⠋ Level map",
        "✳\u{fe0f} Level map",
        "· ✻ Level map",
    ] {
        m.agent_seen(seen(2, title, 102, "s-b"), NOW);
        assert_eq!(m.party(b).unwrap().name, "Level map");
        assert_eq!(m.resolve(a, "Level map"), Ok(b), "{title:?}");
        assert_eq!(m.resolve(a, title), Ok(b), "{title:?}");
    }
    m.agent_seen(seen(2, "🚀 Launch ✳", 102, "s-b"), NOW);
    assert_eq!(m.party(b).unwrap().name, "🚀 Launch ✳");
}

/// The agent of [`three`] in terminal 2 or 3, in a tab renamed to `tab`.
fn tabbed(t: u64, name: &str, tab: Option<&str>) -> SeenAgent {
    let (pid, session) = [(102, "s-b"), (103, "s-c")][usize::from(t == 3)];
    SeenAgent {
        tab_name: tab.map(str::to_owned),
        ..seen(t, name, pid, session)
    }
}

#[test]
fn a_renamed_tab_is_a_second_name() {
    let (mut m, a, b, _) = three();
    m.agent_seen(tabbed(2, "Level map", Some("✳ The\nmap\u{202e}")), NOW);
    assert_eq!(m.party(b).unwrap().tab_name.as_deref(), Some("The map"));
    for to in ["The map", "✳ The map", "Level map"] {
        assert_eq!(m.resolve(a, to), Ok(b), "{to:?}");
    }
    assert_eq!(m.resolve(b, "The map"), Err(SendError::ToSelf));
    let saved = m.saved();
    assert_eq!(Mailbox::restore(saved.clone(), 6).saved(), saved);
    m.agent_seen(tabbed(2, "Level map", None), NOW);
    assert_eq!(m.resolve(a, "The map"), Err(SendError::UnknownAgent));
    m.agent_seen(tabbed(2, "Level map", Some(" ✳ \n")), NOW);
    assert_eq!(m.party(b).unwrap().tab_name, None, "nothing is left of it");
}

#[test]
fn a_tab_name_that_repeats_a_title_is_ambiguous() {
    let (mut m, a, b, c) = three();
    m.agent_seen(tabbed(3, "Loot", Some("Level map")), NOW);
    assert_eq!(
        m.resolve(a, "Level map"),
        Err(SendError::Ambiguous(vec![b, c]))
    );
    assert_eq!(m.resolve(a, "Loot"), Ok(c));
    m.agent_seen(tabbed(3, "Loot", Some("Loot")), NOW);
    assert_eq!(m.resolve(a, "Loot"), Ok(c), "one agent, however named");
}

#[test]
fn an_id_wins_over_a_tab_name() {
    let (mut m, a, b, _) = three();
    m.agent_seen(tabbed(3, "Loot", Some(&b.to_string())), NOW);
    assert_eq!(m.resolve(a, &b.to_string()), Ok(b));
    m.agent_seen(tabbed(3, "Loot", Some("a99")), NOW);
    assert_eq!(m.resolve(a, "a99"), Err(SendError::UnknownAgent));
}

#[test]
fn a_line_break_in_a_name_is_a_space() {
    let (mut m, a, b, _) = three();
    m.agent_seen(seen(2, "Level\r\nmap\u{2028}two", 102, "s-b"), NOW);
    assert_eq!(m.party(b).unwrap().name, "Level map two");
    assert_eq!(m.resolve(a, "Level map two"), Ok(b));
    assert_eq!(m.resolve(a, "Level\nmap two"), Ok(b));
}

#[test]
fn a_hostile_name_is_one_short_printable_line() {
    let long = "x".repeat(100_000);
    let wide = "é ".repeat(5_000);
    for (raw, want) in [
        ("a\u{1b}[31mred\u{7}", Some("a [31mred")),
        ("say \"hi\" 'now'", Some("say \"hi\" 'now'")),
        ("Lev\u{202e}el\u{200b} map", Some("Level map")),
        ("  \t ", Some("Claude Code")),
        ("✳", Some("Claude Code")),
        (long.as_str(), None),
        (wide.as_str(), None),
    ] {
        let (mut m, a, b, _) = three();
        m.agent_seen(seen(2, raw, 102, "s-b"), NOW);
        let name = m.party(b).unwrap().name.clone();
        if let Some(want) = want {
            assert_eq!(name, want);
        }
        assert!(name.chars().count() <= MAX_DISPLAY_NAME);
        assert!(!name.chars().any(char::is_control));
        assert_eq!(m.resolve(a, &name), Ok(b), "{name:?}");
        let saved = m.saved();
        assert_eq!(Mailbox::restore(saved.clone(), 6).saved(), saved);
    }
}

#[test]
fn an_empty_name_names_no_one() {
    let (m, a, ..) = three();
    for to in ["", " \n", "✳", "nobody"] {
        assert_eq!(m.resolve(a, to), Err(SendError::UnknownAgent), "{to:?}");
    }
}

#[test]
fn to_self_is_refused() {
    let (mut m, a, ..) = three();
    assert_eq!(send(&mut m, a, a), Err(SendError::ToSelf));
    assert_eq!(m.resolve(a, "Encounters"), Err(SendError::ToSelf));
    assert_eq!(m.resolve(a, &a.to_string()), Err(SendError::ToSelf));
}

#[test]
fn only_an_open_agent_can_be_named() {
    let (mut m, a, b, c) = three();
    sent(&mut m, a, b);
    sent(&mut m, a, c);
    m.agent_left(term(2));
    m.terminal_closed(term(3), NOW);
    for to in [
        b.to_string(),
        c.to_string(),
        "Level map".into(),
        "Loot".into(),
    ] {
        assert_eq!(m.resolve(a, &to), Err(SendError::UnknownAgent), "{to}");
    }
    assert_eq!(send(&mut m, a, b), Err(SendError::UnknownAgent));
    assert_eq!(send(&mut m, b, a), Err(SendError::UnknownAgent));
    assert!(m.party_at(term(2)).is_none());
    assert_eq!(m.open_parties().map(|p| p.id).collect::<Vec<_>>(), [a]);
}

#[test]
fn an_agent_turned_off_is_refused_both_ways_and_keeps_its_mail_quiet() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    m.set_enabled(b, false);
    assert_eq!(m.resolve(a, "Level map"), Err(SendError::TurnedOff));
    assert_eq!(m.resolve(a, &b.to_string()), Err(SendError::TurnedOff));
    assert_eq!(send(&mut m, a, b), Err(SendError::TurnedOff));
    assert_eq!(send(&mut m, b, a), Err(SendError::TurnedOff));
    assert_eq!(
        (m.next_due(|_| true), m.due_notices(NOW, |_| true)),
        (None, vec![])
    );
    m.set_enabled(b, true);
    assert_eq!(m.due_notices(NOW, |_| true), [b]);
    assert_eq!(state(&m, id), Delivery::Notified);
}

#[test]
fn a_terminal_turned_off_stays_off_for_its_next_agent() {
    let (mut m, a, b, _) = three();
    m.set_enabled(b, false);
    m.agent_left(term(2));
    let next = m.agent_seen(seen(2, "New", 202, "s-n"), NOW);
    assert_ne!(next, b);
    assert_eq!(send(&mut m, a, next), Err(SendError::TurnedOff));
}

// Sizes.

#[test]
fn text_of_16_kib_is_accepted_and_one_byte_more_refused() {
    let (mut m, a, b, _) = three();
    let full = "é".repeat(MAX_MESSAGE_TEXT / 2);
    assert_eq!(full.len(), 16_384);
    assert!(matches!(
        m.send(a, b, full.clone(), NOW),
        Ok(SendOutcome::Sent(_))
    ));
    assert_eq!(m.send(a, b, full + "x", NOW), Err(SendError::TooLong));
    for empty in ["", " \n\t"] {
        assert_eq!(m.send(a, b, empty.into(), NOW), Err(SendError::Empty));
    }
    assert_eq!(m.messages().len(), 1);
}

#[test]
fn the_21st_unread_is_refused() {
    let (mut m, a, b, c) = three();
    m.set_pause_after(50);
    for _ in 0..20 {
        sent(&mut m, a, b);
    }
    m.due_notices(NOW, |_| true);
    assert_eq!(send(&mut m, a, b), Err(SendError::MailboxFull));
    assert_eq!(send(&mut m, c, b), Err(SendError::MailboxFull));
    assert_eq!(m.read(b).len(), 20);
    sent(&mut m, a, b);
}

#[test]
fn a_held_message_keeps_its_place_in_a_filling_mailbox() {
    let (mut m, a, b, c) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    m.set_pause_after(50);
    for _ in 0..19 {
        sent(&mut m, c, b);
    }
    assert_eq!(send(&mut m, c, b), Err(SendError::MailboxFull));
    assert!(m.answer(q.id, Answer::Continue, NOW).unwrap().is_some());
    assert_eq!(m.read(b).len(), 20);
}

#[test]
fn a_full_mailbox_still_hears_from_witty() {
    let (mut m, a, b, c) = three();
    m.set_pause_after(50);
    sent(&mut m, a, b);
    for _ in 0..20 {
        sent(&mut m, c, a);
    }
    m.terminal_closed(term(2), NOW);
    let mail = m.read(a);
    assert_eq!(mail.len(), 21);
    assert_eq!(mail[20].from, Sender::Witty);
}

#[test]
fn the_501st_message_drops_the_oldest_read_one_first() {
    let (mut m, a, b, c) = three();
    let unread = sent(&mut m, a, c);
    let read = sent(&mut m, a, b);
    m.read(b);
    let next = sent(&mut m, a, b);
    for _ in 0..497 {
        m.user_typed(term(1), true, NOW);
        sent(&mut m, a, b);
        m.read(b);
    }
    assert_eq!(m.messages().len(), 500);
    assert!(m.message(read).is_some());
    m.take_changes();
    m.user_typed(term(1), true, NOW);
    let last = sent(&mut m, a, b);
    assert_eq!(m.messages().len(), MAX_KEPT_MESSAGES);
    assert!(m.message(read).is_none(), "the oldest read one");
    assert!(m.message(unread).is_some() && m.message(next).is_some());
    assert_eq!(m.take_changes(), [read, last], "a drop is a change");
}

// Following an agent.

#[test]
fn a_new_session_in_the_terminal_does_not_read_old_mail() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    m.agent_left(term(2));
    let next = m.agent_seen(seen(2, "New", 202, "s-new"), NOW);
    assert_ne!(next, b);
    assert_eq!(state(&m, id), Delivery::Failed(Undelivered::SessionChanged));
    assert_eq!(m.read(next), []);
    let told = m.read(a);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].from, Sender::Witty);
    assert_eq!(
        told[0].text,
        "Your message m1 to agent a2 was not delivered: another session started in its terminal."
    );
}

#[test]
fn the_same_process_keeps_its_mail_through_a_new_session_id() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    assert_eq!(m.agent_seen(seen(2, "New", 102, "s-new"), NOW), b);
    assert_eq!(ids(&m.read(b)), [id]);
}

#[test]
fn an_agent_seen_again_without_its_session_keeps_it() {
    let (mut m, _, b, _) = three();
    m.agent_left(term(2));
    assert_eq!(m.agent_seen(seen(2, "Level map", 102, ""), NOW), b);
    assert_eq!(m.party(b).unwrap().session, Some(sid("s-b")));
}

#[test]
fn the_same_session_in_another_terminal_gets_its_mail() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    assert_eq!(m.due_notices(NOW, |_| true), [b]);
    m.agent_left(term(2));
    assert_eq!(m.agent_seen(seen(9, "Level map", 209, "s-b"), NOW), b);
    assert_eq!(m.party_at(term(9)).unwrap().id, b);
    // The notice went to a process that has ended.
    assert_eq!(m.due_notices(NOW, |_| true), [b]);
    m.terminal_closed(term(2), NOW);
    assert_eq!(ids(&m.read(b)), [id], "its old terminal no longer matters");
}

#[test]
fn closing_the_terminal_fails_unread_mail_and_tells_the_sender() {
    let (mut m, a, b, c) = three();
    let read = sent(&mut m, a, b);
    m.read(b);
    let (one, two) = (sent(&mut m, a, b), sent(&mut m, a, b));
    let other = sent(&mut m, c, b);
    m.terminal_closed(term(2), NOW);
    assert_eq!(state(&m, read), Delivery::Read);
    for id in [one, two, other] {
        assert_eq!(state(&m, id), Delivery::Failed(Undelivered::Closed));
    }
    let told = m.read(a);
    assert_eq!(told.len(), 1, "one message however many failed");
    assert_eq!(
        told[0].text,
        "Your messages m2, m3 to agent a2 were not delivered: its terminal closed."
    );
    assert_eq!(m.read(c).len(), 1);
}

#[test]
fn a_closed_sender_is_told_nothing() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.terminal_closed(term(1), NOW);
    m.terminal_closed(term(2), NOW);
    assert_eq!(m.messages().len(), 1);
}

#[test]
fn an_unknown_process_does_not_read_the_earlier_mail_until_its_id_matches() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let old = sent_after_enter(&mut m, a, b);
    m.agent_left(term(2));
    let new = m.agent_seen(seen(2, "Claude", 202, ""), NOW);
    assert_ne!(new, b);
    assert_eq!(m.read(new), []);
    assert_eq!(state(&m, old), Delivery::Waiting, "kept for now");
    let early = sent(&mut m, a, new);
    // The session is the earlier one: the two are one agent, under the older id.
    assert_eq!(m.agent_seen(seen(2, "Level map", 202, "s-b"), NOW), b);
    assert!(m.party(new).is_none());
    assert_eq!(ids(&m.read(b)), [old, early]);
}

fn sent_after_enter(m: &mut Mailbox, from: PartyId, to: PartyId) -> MessageId {
    m.user_typed(m.party(from).unwrap().terminal.unwrap(), true, NOW);
    sent(m, from, to)
}

#[test]
fn an_id_that_differs_fails_the_earlier_mail_and_keeps_the_new() {
    let (mut m, a, b, _) = three();
    let old = sent(&mut m, a, b);
    m.agent_left(term(2));
    let new = m.agent_seen(seen(2, "Claude", 202, ""), NOW);
    let early = sent(&mut m, a, new);
    assert_eq!(m.agent_seen(seen(2, "Claude", 202, "s-new"), NOW), new);
    assert_eq!(
        state(&m, old),
        Delivery::Failed(Undelivered::SessionChanged)
    );
    assert_eq!(ids(&m.read(new)), [early]);
}

#[test]
fn joining_keeps_the_higher_count_and_the_open_question() {
    for (old_count, new_count) in [(6, 2), (2, 6)] {
        let (mut m, a, b, _) = three();
        for _ in 0..old_count {
            sent(&mut m, a, b);
        }
        m.agent_left(term(2));
        let new = m.agent_seen(seen(2, "Claude", 202, ""), NOW);
        for _ in 0..new_count {
            sent(&mut m, a, new);
        }
        let open = (new_count == 6).then(|| asked(&mut m, a, new));
        m.agent_seen(seen(2, "Claude", 202, "s-b"), NOW);
        if let Some(q) = open {
            assert_eq!(m.questions().next().map(|q| (q.from, q.to)), Some((a, b)));
            assert_eq!(send(&mut m, b, a), Err(SendError::AlreadyAsking));
            m.answer(q.id, Answer::Withdrawn, NOW).unwrap();
        }
        asked(&mut m, b, a);
    }
}

#[test]
fn joining_keeps_a_stop_from_either_side() {
    for stop_new in [false, true] {
        let (mut m, a, b, _) = three();
        sent(&mut m, a, b);
        if !stop_new {
            m.set_pair_stopped(a, b, true);
        }
        m.agent_left(term(2));
        let new = m.agent_seen(seen(2, "Claude", 202, ""), NOW);
        sent(&mut m, a, new);
        if stop_new {
            m.set_pair_stopped(a, new, true);
        }
        m.agent_seen(seen(2, "Claude", 202, "s-b"), NOW);
        assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
    }
}

/// What is learned about an agent after an upgrade, in every order.
const ORDERS: [&[(u32, &str)]; 5] = [
    &[(102, "")],
    &[(102, ""), (102, "s-b")],
    &[(102, "s-b")],
    &[(0, "s-b")],
    &[(0, "s-b"), (102, "s-b")],
];

#[test]
fn an_agent_seen_before_its_process_and_session_is_the_same_agent() {
    for order in ORDERS {
        let (mut m, a, b, _) = three();
        let old = sent(&mut m, a, b);
        let mut m = Mailbox::restore(m.saved(), 6);
        m.keep_terminals(|_| true);
        m.agent_seen(seen(1, "Encounters", 101, "s-a"), NOW);
        let new = m.agent_seen(seen(2, "Level map", 0, ""), NOW);
        assert_ne!(new, b);
        let mut mail = vec![old];
        mail.extend((0..5).map(|_| sent(&mut m, a, new)));
        m.set_pair_stopped(a, new, true);
        for &(pid, session) in order {
            assert_eq!(
                m.agent_seen(seen(2, "Level map", pid, session), NOW),
                b,
                "{order:?}"
            );
        }
        assert!(m.party(new).is_none(), "{order:?}");
        assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped), "{order:?}");
        assert_eq!(m.pairs().next().unwrap().count, 5, "{order:?}");
        assert_eq!(ids(&m.read(b)), mail, "{order:?}");
        assert_eq!(m.read(a), [], "{order:?}");
    }
}

#[test]
fn an_agent_of_another_session_is_not_joined_by_a_process() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.read(b);
    // Suspended, another agent runs, and the first is back in front.
    m.agent_left(term(2));
    let other = m.agent_seen(seen(2, "Other", 0, "s-other"), NOW);
    let id = sent(&mut m, a, other);
    for session in ["", "s-b"] {
        assert_eq!(m.agent_seen(seen(2, "Level map", 102, session), NOW), b);
    }
    assert_eq!(state(&m, id), Delivery::Failed(Undelivered::SessionChanged));
    assert_eq!(m.read(b), []);
}

#[test]
fn a_session_back_in_a_new_process_is_announced_again_in_every_order() {
    let orders: [&[(u32, &str)]; 4] = [
        &[(202, "s-b")],
        &[(202, ""), (0, "s-b")],
        &[(202, ""), (202, "s-b")],
        &[(0, ""), (0, "s-b"), (202, "s-b")],
    ];
    for order in orders {
        let (mut m, a, b, _) = three();
        let id = sent(&mut m, a, b);
        m.due_notices(NOW, |_| true);
        m.agent_left(term(2));
        for &(pid, session) in order {
            m.agent_seen(seen(2, "Level map", pid, session), NOW);
        }
        assert_eq!(state(&m, id), Delivery::Waiting, "{order:?}");
        assert_eq!(m.due_notices(NOW, |_| true), [b], "{order:?}");
        m.agent_seen(seen(2, "Level map", 202, "s-b"), NOW);
        assert_eq!(m.due_notices(NOW, |_| true), [], "{order:?}");
    }
}

#[test]
fn a_stop_follows_the_agent_that_asked_through_a_join() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.agent_left(term(1));
    let new = m.agent_seen(seen(1, "Claude", 201, ""), NOW);
    six(&mut m, new, b);
    let q = asked(&mut m, new, b);
    m.answer(q.id, Answer::Stop, NOW).unwrap();
    assert_eq!(m.agent_seen(seen(1, "Claude", 201, "s-a"), NOW), a);
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
    m.user_typed(term(1), true, NOW);
    sent(&mut m, a, b);
}

#[test]
fn resuming_a_session_in_a_running_process_joins_its_closed_party() {
    let (mut m, a, b, c) = three();
    let to_c = sent(&mut m, a, c);
    let to_b = sent(&mut m, a, b);
    m.agent_left(term(2));
    // The process in terminal 3 resumes the session that ran in terminal 2.
    assert_eq!(m.agent_seen(seen(3, "Level map", 103, "s-b"), NOW), b);
    assert!(m.party(c).is_none());
    assert_eq!(ids(&m.read(b)), [to_c, to_b]);
    let joined = m.party(b).unwrap();
    assert_eq!(joined.terminal, Some(term(3)));
    assert_eq!(joined.process, Some(process(103)));
}

#[test]
fn agents_that_wrote_to_each_other_can_be_joined() {
    let (mut m, _, b, c) = three();
    let id = sent(&mut m, b, c);
    for _ in 0..5 {
        sent(&mut m, c, b);
    }
    asked(&mut m, b, c);
    m.agent_left(term(2));
    assert_eq!(m.agent_seen(seen(3, "Level map", 103, "s-b"), NOW), b);
    assert_eq!(m.questions().count(), 0, "no one is left to ask about");
    assert_eq!(m.pairs().count(), 0);
    assert_eq!(m.reply(b, id, "x".into(), NOW), Err(SendError::ToSelf));
}

#[test]
fn one_session_open_twice_is_never_guessed() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    assert_eq!(m.party_of_session(&claude(), &sid("s-b")).unwrap().id, b);
    let twin = m.agent_seen(seen(9, "Level map", 209, "s-b"), NOW);
    assert_ne!(twin, b);
    assert_eq!(
        m.party_of_session(&claude(), &sid("s-b")),
        Err(SendError::Ambiguous(vec![b, twin]))
    );
    assert_eq!(m.read(twin), []);
    assert_eq!(state(&m, id), Delivery::Waiting);
    m.agent_left(term(2));
    let left = m.party_of_session(&claude(), &sid("s-b")).unwrap();
    assert_eq!((left.id, left.terminal), (b, Some(term(9))));
    let other = AdapterId::new("codex").unwrap();
    assert_eq!(
        m.party_of_session(&other, &sid("s-b")),
        Err(SendError::UnknownAgent)
    );
}

#[test]
fn when_one_of_two_with_a_session_goes_the_other_takes_its_mail_and_stop() {
    type Step = fn(&mut Mailbox);
    let ways: [(&str, Step); 4] = [
        ("exits", |m| m.agent_left(term(2))),
        ("closes", |m| m.terminal_closed(term(2), NOW)),
        ("replaced by another session", |m| {
            m.agent_seen(seen(2, "New", 302, "s-new"), NOW);
        }),
        ("replaced by an unknown one", |m| {
            m.agent_seen(seen(2, "New", 302, ""), NOW);
        }),
    ];
    for (label, go) in ways {
        for goes_first in [false, true] {
            let mut m = Mailbox::new(6);
            let a = m.agent_seen(seen(1, "Encounters", 101, "s-a"), NOW);
            // The one that goes is the older of the two, or the newer.
            let (goes, stays) = if goes_first {
                let goes = m.agent_seen(seen(2, "Level map", 102, "s-b"), NOW);
                (goes, m.agent_seen(seen(9, "Level map", 109, "s-b"), NOW))
            } else {
                let stays = m.agent_seen(seen(9, "Level map", 109, "s-b"), NOW);
                (m.agent_seen(seen(2, "Level map", 102, "s-b"), NOW), stays)
            };
            let (one, two) = (sent(&mut m, a, goes), sent(&mut m, a, stays));
            assert_eq!(m.due_notices(NOW, |_| true).len(), 2);
            m.set_pair_stopped(a, goes, true);
            go(&mut m);
            let joined = m.party_at(term(9)).unwrap().clone();
            assert_eq!(joined.id, goes.min(stays), "{label}");
            assert_eq!(joined.process, Some(process(109)), "{label}");
            assert_eq!(
                (state(&m, one), state(&m, two)),
                (Delivery::Waiting, Delivery::Notified),
                "{label}: only what the other was told is announced again"
            );
            assert_eq!(send(&mut m, a, joined.id), Err(SendError::PairStopped));
            assert_eq!(ids(&m.read(joined.id)), [one, two], "{label}");
            assert_eq!(m.read(a), [], "{label}: nothing failed");
        }
    }
}

#[test]
fn with_three_of_one_session_its_mail_waits_until_one_is_left() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    for t in [8, 9] {
        m.agent_seen(
            seen(t, "Level map", 100 + u32::try_from(t).unwrap(), "s-b"),
            NOW,
        );
    }
    m.agent_left(term(2));
    assert!(!m.is_open(b), "either of two could be meant");
    // The one in terminal 8 goes on with another session.
    m.agent_seen(seen(8, "Level map", 108, "s-8"), NOW);
    assert_eq!(m.party_at(term(9)).unwrap().id, b);
    assert_eq!(ids(&m.read(b)), [id]);
}

#[test]
fn a_twin_keeps_its_own_terminals_choice() {
    let (mut m, _, b, _) = three();
    m.agent_seen(seen(9, "Level map", 109, "s-b"), NOW);
    m.set_enabled(b, false);
    m.agent_left(term(2));
    assert!(m.party_at(term(9)).unwrap().enabled);
}

#[test]
fn a_process_learned_late_is_the_same_agent() {
    let mut m = Mailbox::new(6);
    let p = m.agent_seen(seen(1, "One", 0, ""), NOW);
    assert_eq!(m.agent_seen(seen(1, "One", 0, "s-1"), NOW), p);
    assert_eq!(m.agent_seen(seen(1, "One", 11, "s-1"), NOW), p);
    assert_eq!(m.agent_seen(seen(1, "One", 11, ""), NOW), p);
    // Another process, though no one said that the first had left.
    assert_ne!(m.agent_seen(seen(1, "One", 12, ""), NOW), p);
    assert_eq!(m.open_parties().count(), 1);
}

#[test]
fn a_different_session_with_no_process_known_is_a_different_agent() {
    let (mut m, a, _, _) = three();
    let p = m.agent_seen(seen(5, "Five", 0, "s-5"), NOW);
    let id = sent(&mut m, a, p);
    let next = m.agent_seen(seen(5, "Five", 0, "s-6"), NOW);
    assert_ne!(next, p);
    assert_eq!(state(&m, id), Delivery::Failed(Undelivered::SessionChanged));
}

#[test]
fn parties_do_not_pile_up() {
    let mut m = Mailbox::new(6);
    for i in 0..200 {
        m.agent_seen(seen(1, "One", 1000 + i, &format!("s-{i}")), NOW);
        m.agent_left(term(1));
    }
    assert_eq!(
        m.saved().parties.len(),
        1,
        "the last, still in its terminal"
    );
    m.terminal_closed(term(1), NOW);
    assert_eq!(m.saved().parties.len(), 0);
}

/// Fills the mailbox with read messages between two agents, so that every older one is dropped.
fn push_out(m: &mut Mailbox, from: PartyId, to: PartyId) {
    let t = m.party(from).unwrap().terminal.unwrap();
    for _ in 0..MAX_KEPT_MESSAGES {
        m.user_typed(t, true, NOW);
        sent(m, from, to);
        m.read(to);
    }
}

#[test]
fn a_party_goes_with_its_last_message() {
    let (mut m, a, b, c) = three();
    sent(&mut m, b, a);
    m.read(a);
    m.terminal_closed(term(2), NOW);
    assert!(m.party(b).is_some());
    push_out(&mut m, a, c);
    assert!(m.party(b).is_none());
    assert!(m.pairs().all(|p| p.a != b && p.b != b));
}

#[test]
fn a_stop_outlives_the_messages() {
    for by_view in [false, true] {
        for cold in [false, true] {
            let (mut m, a, b, mut c) = three();
            six(&mut m, a, b);
            let q = asked(&mut m, b, a);
            m.answer(q.id, Answer::Stop, NOW).unwrap();
            if by_view {
                m.set_pair_stopped(a, b, true);
            }
            if cold {
                m = Mailbox::restore(m.saved(), 6);
                m.keep_terminals(|_| false);
                assert_eq!(m.agent_seen(seen(1, "Back", 401, "s-a"), NOW), a);
                c = m.agent_seen(seen(3, "Back", 403, "s-c"), NOW);
            } else {
                m.terminal_closed(term(2), NOW);
            }
            push_out(&mut m, c, a);
            assert!(m.messages().iter().all(|m| m.to != b));
            let saved = m.saved();
            let mut m = Mailbox::restore(saved.clone(), 6);
            assert_eq!(m.saved(), saved);
            m.keep_terminals(|_| true);
            m.agent_seen(seen(1, "Back", 401, "s-a"), NOW);
            assert_eq!(m.agent_seen(seen(5, "Level map", 501, "s-b"), NOW), b);
            assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
            assert_eq!(send(&mut m, b, a), Err(SendError::PairStopped));
            m.user_typed(term(5), true, NOW);
            assert_eq!(send(&mut m, b, a).is_ok(), !by_view, "as any stop");
        }
    }
}

#[test]
fn at_most_200_departed_agents_are_kept_for_a_stop() {
    let (mut m, a, b, c) = three();
    let mut departed = Vec::new();
    for i in 0..203 {
        let p = m.agent_seen(seen(100 + i, "Gone", 0, &format!("s-gone-{i}")), NOW);
        sent(&mut m, p, a);
        m.read(a);
        m.set_pair_stopped(p, a, true);
        m.terminal_closed(term(100 + i), NOW);
        departed.push(p);
    }
    push_out(&mut m, b, c);
    let kept: Vec<PartyId> = departed
        .iter()
        .copied()
        .filter(|p| m.party(*p).is_some())
        .collect();
    assert_eq!(kept, departed[3..], "the oldest go first");
    assert_eq!(m.pairs().filter(|p| p.stopped.is_some()).count(), 200);
    let saved = m.saved();
    assert_eq!(Mailbox::restore(saved.clone(), 6).saved(), saved);
    // The agent they were all kept apart from departs last of all. One of them makes room for it.
    m.agent_seen(seen(1, "Claude", 301, ""), NOW);
    assert!(m.party(a).is_some() && m.party(departed[3]).is_none());
    assert_eq!(m.pairs().filter(|p| p.stopped.is_some()).count(), 199);
}

#[test]
fn a_stop_with_an_agent_that_cannot_come_back_is_dropped() {
    let (mut m, a, b, c) = three();
    let p = m.agent_seen(seen(5, "Five", 105, ""), NOW);
    sent(&mut m, p, b);
    m.read(b);
    m.set_pair_stopped(p, b, true);
    m.terminal_closed(term(5), NOW);
    m.terminal_closed(term(2), NOW);
    push_out(&mut m, a, c);
    assert!(m.party(p).is_none() && m.party(b).is_none());
    assert_eq!(m.pairs().filter(|p| p.stopped.is_some()).count(), 0);
}

// Reading, replying, failing.

#[test]
fn a_reply_goes_to_the_messages_sender_and_counts() {
    let (mut m, a, b, c) = three();
    let id = sent(&mut m, a, b);
    assert_eq!(
        m.reply(c, id, "mine?".into(), NOW),
        Err(SendError::UnknownMessage)
    );
    assert_eq!(
        m.reply(b, MessageId::from(99), "x".into(), NOW),
        Err(SendError::UnknownMessage)
    );
    m.read(b);
    let Ok(SendOutcome::Sent(answer)) = m.reply(b, id, "40 tiles".into(), NOW) else {
        panic!("not sent");
    };
    let got = m.read(a);
    assert_eq!((got[0].id, got[0].reply_to), (answer, Some(id)));
    assert_eq!(got[0].state, Delivery::Read);
    for _ in 0..4 {
        m.reply(b, id, "more".into(), NOW).unwrap();
    }
    assert!(matches!(
        m.reply(b, id, "more".into(), NOW),
        Ok(SendOutcome::Ask(_))
    ));
    assert_eq!(newest(&m).reply_to, Some(id));
}

#[test]
fn a_reply_to_a_closed_sender_fails_and_its_message_stays_readable() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    m.terminal_closed(term(1), NOW);
    assert_eq!(ids(&m.read(b)), [id]);
    assert_eq!(m.reply(b, id, "x".into(), NOW), Err(SendError::SenderGone));
    // The session is opened again: the same agent.
    assert_eq!(m.agent_seen(seen(7, "Encounters", 301, "s-a"), NOW), a);
    assert!(m.reply(b, id, "x".into(), NOW).is_ok());
}

#[test]
fn a_message_from_witty_counts_for_no_pair_and_cannot_be_answered() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.terminal_closed(term(2), NOW);
    let pairs: Vec<_> = m.pairs().copied().collect();
    assert_eq!((pairs.len(), pairs[0].count), (1, 1));
    let told = m.read(a);
    assert_eq!(told[0].from, Sender::Witty);
    assert_eq!(
        m.reply(a, told[0].id, "why?".into(), NOW),
        Err(SendError::UnknownMessage)
    );
}

#[test]
fn read_returns_each_message_once_oldest_first() {
    let (mut m, a, b, c) = three();
    let want = [sent(&mut m, a, b), sent(&mut m, c, b), sent(&mut m, a, b)];
    m.take_changes();
    assert_eq!(ids(&m.read(b)), want);
    assert_eq!(m.take_changes(), want);
    assert_eq!((m.read(b), m.take_changes()), (vec![], vec![]));
    assert_eq!(m.read(PartyId::from(99)), []);
}

#[test]
fn a_failed_wake_fails_only_what_was_announced() {
    let (mut m, a, b, _) = three();
    let first = sent(&mut m, a, b);
    m.due_notices(NOW, |_| true);
    let second = sent(&mut m, a, b);
    m.wake_failed(b, format!("no\nthread{}", "x".repeat(9_000)), NOW);
    let Delivery::Failed(Undelivered::Wake(why)) = state(&m, first) else {
        panic!("{:?}", state(&m, first));
    };
    assert!(why.starts_with("no thread") && why.chars().count() <= MAX_WAKE_REASON);
    assert_eq!(state(&m, second), Delivery::Waiting);
    assert_eq!(
        m.read(a)[0].text,
        "Your message m1 to agent a2 was not delivered: Witty could not wake it."
    );
}

#[test]
fn only_unread_mail_can_be_discarded() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let read = m.messages()[0].id;
    asked(&mut m, a, b);
    let held = newest(&m).id;
    m.user_typed(term(2), true, NOW);
    assert!(!m.discard(read) && !m.discard(held) && !m.discard(MessageId::from(99)));
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    assert!(m.discard(id));
    assert_eq!(state(&m, id), Delivery::Failed(Undelivered::Discarded));
    assert!(!m.discard(id));
    assert_eq!((m.read(b), m.due_notices(NOW, |_| true)), (vec![], vec![]));
}

// Notices.

#[test]
fn a_notice_waits_five_seconds_after_the_last_key() {
    let (mut m, a, b, _) = three();
    m.user_typed(term(2), false, UnixMillis(0));
    for _ in 0..3 {
        sent(&mut m, a, b);
    }
    assert_eq!(m.next_due(|_| true), Some(UnixMillis(5000)));
    assert_eq!(m.due_notices(UnixMillis(4999), |_| true), []);
    assert_eq!(m.due_notices(UnixMillis(5000), |_| true), [b]);
    assert_eq!(m.due_notices(UnixMillis(9000), |_| true), []);
    assert_eq!(m.next_due(|_| true), None);
    sent(&mut m, a, b);
    assert_eq!(m.due_notices(UnixMillis(9000), |_| true), [b]);
}

#[test]
fn mail_waits_while_its_agent_cannot_be_woken() {
    let (mut m, a, b, c) = three();
    let id = sent(&mut m, a, b);
    let other = sent(&mut m, a, c);
    m.user_typed(term(2), false, UnixMillis(0));
    let only_c = |p: &Party| p.id == c;
    assert_eq!(m.next_due(only_c), Some(UnixMillis(0)));
    assert_eq!(m.due_notices(UnixMillis(9000), only_c), [c]);
    assert_eq!(state(&m, other), Delivery::Notified);
    assert_eq!(state(&m, id), Delivery::Waiting);
    assert_eq!(m.next_due(only_c), None, "no deadline to spin on");
    assert!(m.next_due(|_| true).unwrap() <= UnixMillis(9000));
    assert_eq!(m.due_notices(UnixMillis(9000), |_| true), [b]);
}

#[test]
fn an_agent_that_can_be_woken_again_still_waits_for_the_last_key() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.user_typed(term(2), false, UnixMillis(7000));
    assert_eq!(m.due_notices(UnixMillis(8000), |_| false), []);
    assert_eq!(m.next_due(|_| true), Some(UnixMillis(12_000)));
    assert_eq!(m.due_notices(UnixMillis(11_999), |_| true), []);
    assert_eq!(m.due_notices(UnixMillis(12_000), |_| true), [b]);
}

#[test]
fn mail_that_could_not_be_announced_is_announced_once_after_a_restart() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    assert_eq!(m.due_notices(NOW, |_| false), []);
    let mut m = Mailbox::restore(m.saved(), 6);
    m.keep_terminals(|_| true);
    m.agent_seen(seen(2, "Level map", 102, "s-b"), NOW);
    assert_eq!(state(&m, id), Delivery::Waiting);
    assert_eq!(m.due_notices(NOW, |_| false), []);
    assert_eq!(m.due_notices(NOW, |_| true), [b]);
    assert_eq!(m.due_notices(NOW, |_| true), []);
}

#[test]
fn a_lost_notice_is_given_again_once_for_all_its_mail() {
    let (mut m, a, b, c) = three();
    let (one, two) = (sent(&mut m, a, b), sent(&mut m, a, b));
    let other = sent(&mut m, a, c);
    assert_eq!(m.due_notices(NOW, |_| true), [b, c]);
    m.take_changes();
    m.notice_lost(b);
    assert_eq!(m.take_changes(), [one, two]);
    m.notice_lost(b);
    assert_eq!(m.take_changes(), [], "nothing is left to turn back");
    assert_eq!(state(&m, one), Delivery::Waiting);
    assert_eq!(state(&m, other), Delivery::Notified, "another agent's");
    assert_eq!(m.due_notices(NOW, |_| false), []);
    assert_eq!(m.due_notices(NOW, |_| true), [b]);
    assert_eq!(m.due_notices(NOW, |_| true), []);
}

#[test]
fn a_lost_notice_still_waits_for_the_last_key() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.due_notices(UnixMillis(0), |_| true);
    m.user_typed(term(2), false, UnixMillis(1000));
    m.notice_lost(b);
    assert_eq!(m.next_due(|_| true), Some(UnixMillis(6000)));
    assert_eq!(m.due_notices(UnixMillis(5999), |_| true), []);
    assert_eq!(m.due_notices(UnixMillis(6000), |_| true), [b]);
}

#[test]
fn a_lost_notice_leaves_settled_and_held_mail_alone() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    m.user_typed(term(1), true, NOW);
    let discarded = sent(&mut m, a, b);
    m.discard(discarded);
    m.set_pause_after(1);
    asked(&mut m, a, b);
    let before = m.saved();
    m.take_changes();
    m.notice_lost(b);
    assert_eq!((m.saved(), m.take_changes()), (before, vec![]));
}

#[test]
fn an_agent_that_is_not_open_has_no_notice_to_lose() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    m.due_notices(NOW, |_| true);
    m.notice_lost(PartyId::from(99));
    m.agent_left(term(2));
    m.notice_lost(b);
    assert_eq!(state(&m, id), Delivery::Notified);
    m.terminal_closed(term(2), NOW);
    m.notice_lost(b);
    assert_eq!(state(&m, id), Delivery::Failed(Undelivered::Closed));
}

#[test]
fn a_lost_notice_is_given_once_after_a_restart() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.due_notices(NOW, |_| true);
    m.notice_lost(b);
    let saved = m.saved();
    let mut m = Mailbox::restore(saved.clone(), 6);
    assert_eq!(m.saved(), saved);
    m.keep_terminals(|_| true);
    m.agent_seen(seen(2, "Level map", 102, "s-b"), NOW);
    assert_eq!(m.due_notices(NOW, |_| true), [b]);
    assert_eq!(m.due_notices(NOW, |_| true), []);
}

#[test]
fn an_agent_that_left_gets_no_notice() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.agent_left(term(2));
    assert_eq!(
        (m.next_due(|_| true), m.due_notices(NOW, |_| true)),
        (None, vec![])
    );
    m.agent_seen(seen(2, "Level map", 102, "s-b"), NOW);
    assert_eq!(m.due_notices(NOW, |_| true), [b]);
}

#[test]
fn a_clock_set_back_holds_a_notice_five_seconds_at_most() {
    let (mut m, a, b, _) = three();
    m.user_typed(term(2), false, UnixMillis(u64::MAX));
    sent(&mut m, a, b);
    assert_eq!(m.next_due(|_| true), Some(UnixMillis(u64::MAX)));
    assert_eq!(m.due_notices(UnixMillis(100), |_| true), []);
    assert_eq!(m.next_due(|_| true), Some(UnixMillis(5100)));
    assert_eq!(m.due_notices(UnixMillis(5100), |_| true), [b]);
}

// Saving.

#[test]
fn restore_keeps_messages_stops_and_counts() {
    let (mut m, a, b, c) = three();
    six(&mut m, a, b);
    sent(&mut m, a, c);
    sent(&mut m, c, b);
    m.set_pair_stopped(a, c, true);
    let q = asked(&mut m, a, b);
    let held = newest(&m).id;
    let before = m.saved();
    let mut m = Mailbox::restore(before.clone(), 6);
    let mut want = before;
    want.messages.last_mut().unwrap().state = Delivery::Failed(Undelivered::UserStopped);
    assert_eq!(m.saved(), want);
    assert_eq!(Mailbox::restore(want.clone(), 6).saved(), want);
    assert_eq!(state(&m, held), Delivery::Failed(Undelivered::UserStopped));
    assert!(m.answer(q.id, Answer::Continue, NOW).is_err());
    m.keep_terminals(|_| true);
    assert_eq!(m.saved(), want);
    for (t, name, pid, s) in [
        (1, "Encounters", 101, "s-a"),
        (2, "Level map", 102, "s-b"),
        (3, "Loot", 103, "s-c"),
    ] {
        m.agent_seen(seen(t, name, pid, s), NOW);
    }
    assert_eq!(send(&mut m, a, c), Err(SendError::PairStopped));
    asked(&mut m, a, b);
}

#[test]
fn an_upgrade_does_not_announce_mail_twice() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    m.due_notices(NOW, |_| true);
    let mut m = Mailbox::restore(m.saved(), 6);
    m.keep_terminals(|_| true);
    let saved = m.saved();
    for order in ORDERS {
        for unknown_first in [false, true] {
            let mut m = Mailbox::restore(saved.clone(), 6);
            m.keep_terminals(|_| true);
            if unknown_first {
                m.agent_seen(seen(2, "Level map", 0, ""), NOW);
            }
            for &(pid, session) in order {
                m.agent_seen(seen(2, "Level map", pid, session), NOW);
            }
            assert_eq!(m.due_notices(NOW, |_| true), [], "{order:?}");
            assert_eq!(m.read(b).len(), 1);
        }
    }
}

#[test]
fn after_a_cold_start_mail_waits_for_its_session() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    m.due_notices(NOW, |_| true);
    let mut m = Mailbox::restore(m.saved(), 6);
    m.keep_terminals(|_| false);
    // The same terminal id, and even the same process id, belong to another agent now.
    let other = m.agent_seen(seen(2, "Other", 102, "s-other"), NOW);
    assert_ne!(other, b);
    assert_eq!(m.read(other), []);
    assert_eq!(state(&m, id), Delivery::Waiting);
    m.terminal_closed(term(2), NOW);
    assert_eq!(state(&m, id), Delivery::Waiting);
    assert_eq!(m.agent_seen(seen(5, "Level map", 500, "s-b"), NOW), b);
    assert_eq!(m.due_notices(NOW, |_| true), [b], "announced again");
    assert_eq!(ids(&m.read(b)), [id]);
}

#[test]
fn ids_are_not_issued_again_after_a_restart() {
    let (mut m, _, _, c) = three();
    m.terminal_closed(term(3), NOW);
    let mut m = Mailbox::restore(m.saved(), 6);
    let next = m.agent_seen(seen(4, "Four", 104, "s-4"), NOW);
    assert!(next > c);
}

#[test]
fn a_damaged_file_is_tolerated() {
    let (mut m, a, b, c) = three();
    let id = sent(&mut m, a, b);
    let mut saved = m.saved();
    let good = saved.messages[0].clone();
    let ghost = PartyId::from(900);
    let party = saved.parties[0].clone();
    saved.parties.extend([
        Party {
            name: "copy".into(),
            ..party.clone()
        },
        Party {
            id: PartyId::from(0),
            ..party.clone()
        },
        Party {
            id: PartyId::from(ID_LIMIT),
            ..party
        },
    ]);
    let with = |id: u64, from: Sender, to: PartyId| AgentMessage {
        id: MessageId::from(id),
        from,
        to,
        text: "é".repeat(MAX_MESSAGE_TEXT),
        ..good.clone()
    };
    saved.messages = (0..2000)
        .map(|i| with(5000 - i, Sender::Agent(a), b))
        .chain([
            good.clone(),
            with(id.get(), Sender::Agent(a), b),
            with(7000, Sender::Agent(ghost), b),
            with(7001, Sender::Witty, ghost),
            with(u64::MAX, Sender::Witty, b),
            with(0, Sender::Witty, b),
        ])
        .collect();
    let pair = |a, b, count, stopped| Pair {
        a,
        b,
        count,
        stopped,
    };
    saved.pairs = vec![
        pair(b, a, 3, None),
        pair(a, b, 1, Some(PairStop::Asked(ghost))),
        pair(a, a, 9, None),
        pair(a, ghost, 9, None),
        pair(b, c, u32::MAX, None),
    ];
    (saved.last_party, saved.last_message) = (u64::MAX, u64::MAX);
    let mut m = Mailbox::restore(saved, 6);
    let after = m.saved();
    assert_eq!(after.parties.len(), 3);
    assert_eq!(after.messages.len(), MAX_KEPT_MESSAGES);
    assert!(after.messages.is_sorted_by_key(|m| m.id));
    assert!(
        after
            .messages
            .iter()
            .all(|m| m.text.len() <= MAX_MESSAGE_TEXT)
    );
    assert_eq!(after.messages.last().unwrap().id, MessageId::from(5000));
    assert_eq!(after.pairs.len(), 2);
    assert_eq!((after.pairs[0].a, after.pairs[0].b), (a, b));
    assert_eq!(after.pairs[0].count, 3);
    assert!(after.pairs[0].stopped.is_some());
    assert_eq!(Mailbox::restore(after.clone(), 6).saved(), after);
    let next = m.agent_seen(seen(8, "New", 108, "s-8"), NOW);
    assert_eq!(next, PartyId::from(901));
    m.agent_seen(seen(3, "Loot", 103, "s-c"), NOW);
    assert_eq!(sent(&mut m, next, c), MessageId::from(7002));
}

#[test]
fn ids_issued_after_a_damaged_file_survive_the_next_restore() {
    for last in [ID_LIMIT - 1, ID_LIMIT - 2, ID_LIMIT / 2 + 1] {
        let mut m = Mailbox::restore(
            SavedMailbox {
                last_party: last,
                last_message: last,
                ..SavedMailbox::default()
            },
            6,
        );
        let a = m.agent_seen(seen(1, "Encounters", 101, "s-a"), NOW);
        let b = m.agent_seen(seen(2, "Level map", 102, "s-b"), NOW);
        let id = sent(&mut m, a, b);
        let saved = m.saved();
        assert_eq!(saved.messages.len(), 1);
        let again = Mailbox::restore(saved.clone(), 6);
        assert_eq!(again.saved(), saved, "last id {last}");
        assert!(again.message(id).is_some());
    }
}

#[test]
fn an_empty_file_restores_an_empty_mailbox() {
    let mut m = Mailbox::restore(SavedMailbox::default(), 6);
    m.keep_terminals(|_| true);
    m.agent_left(term(1));
    m.terminal_closed(term(1), NOW);
    m.user_typed(term(1), true, NOW);
    m.wake_failed(PartyId::from(1), "x".into(), NOW);
    m.set_pair_stopped(PartyId::from(1), PartyId::from(2), true);
    m.set_enabled(PartyId::from(1), false);
    assert_eq!(m.saved(), SavedMailbox::default());
}

/// Every operation in a fixed pseudo-random order, with the clock jumping both ways.
#[test]
fn any_order_of_calls_keeps_the_mailbox_whole() {
    let mut rng = 7_u64;
    let mut pick = move |n: u64| {
        rng = rng
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (rng >> 33) % n
    };
    let mut m = Mailbox::new(3);
    for step in 0..10_000 {
        let now = UnixMillis([0, 4_000, 9_000, u64::MAX][usize::try_from(pick(4)).unwrap()]);
        let t = 1 + pick(4);
        let known: Vec<PartyId> = m.parties.keys().copied().collect();
        let party = |pick: &mut dyn FnMut(u64) -> u64| {
            let n = u64::try_from(known.len()).unwrap() + 1;
            let i = usize::try_from(pick(n)).unwrap();
            known.get(i).copied().unwrap_or(PartyId::from(9_999))
        };
        let (a, b) = (party(&mut pick), party(&mut pick));
        match pick(24) {
            0..=2 => {
                let pid = u32::try_from(pick(6)).unwrap();
                let session = ["", "s-1", "s-2", "s-3", "s-4"][usize::try_from(pick(5)).unwrap()];
                let id = m.agent_seen(seen(t, "Agent", pid, session), now);
                assert_eq!(m.party_at(term(t)).map(|p| p.id), Some(id));
            }
            3 => m.agent_left(term(t)),
            4 if step % 3 == 0 => {
                m.terminal_closed(term(t), now);
                assert!(m.party_at(term(t)).is_none());
            }
            5 => m.user_typed(term(t), pick(2) == 0, now),
            6 => {
                m.read(a);
            }
            7 => {
                m.due_notices(now, |_| true);
                assert!(
                    m.next_due(|_| true)
                        .is_none_or(|d| d.0 <= now.0.saturating_add(5_000))
                );
            }
            8 => {
                let answer = [Answer::Continue, Answer::Stop, Answer::Withdrawn];
                let open = m.questions().next();
                if let Some(q) = open {
                    let _ = m.answer(q.id, answer[usize::try_from(pick(3)).unwrap()], now);
                }
            }
            9 => m.wake_failed(a, "no".into(), now),
            10 if step % 5 == 0 => m.set_pair_stopped(a, b, pick(3) == 0),
            11 if step % 50 == 0 => {
                m = Mailbox::restore(m.saved(), 3);
                m.keep_terminals(|t| t.get() % 2 == 0);
            }
            12 => {
                if let Some(id) = m.messages().last().map(|m| m.id) {
                    let _ = m.reply(a, id, "re".into(), now);
                }
            }
            _ => {
                let open = |t| m.party_at(term(t)).map(|p| p.id);
                if let (Some(a), Some(b)) = (open(t), open(1 + pick(4))) {
                    let _ = m.send(a, b, "hi".into(), now);
                }
            }
        }
        if step % 10 == 0 {
            check(&m);
        }
    }
    assert_eq!(m.messages().len(), 500, "the walk reached the cap");
}

fn check(m: &Mailbox) {
    let saved = m.saved();
    assert!(saved.messages.len() <= MAX_KEPT_MESSAGES);
    assert!(saved.messages.is_sorted_by(|a, b| a.id < b.id));
    let held = saved
        .messages
        .iter()
        .filter(|m| m.state == Delivery::NotSent);
    assert_eq!(held.count(), m.questions().count());
    let asked: Vec<_> = m.questions().collect();
    assert!(asked.iter().all(|q| m.is_open(q.from)));
    let between: BTreeSet<_> = asked.iter().map(|q| pair::key(q.from, q.to)).collect();
    assert_eq!(between.len(), asked.len(), "one question for a pair");
    for (id, e) in &m.parties {
        let twins = m
            .open_parties()
            .filter(|p| p.session.is_some())
            .filter(|p| p.adapter == e.party.adapter && p.session == e.party.session);
        assert!(m.is_open(*id) || twins.count() != 1, "joined at once");
    }
    for message in &saved.messages {
        assert!(m.party(message.to).is_some());
        if let Sender::Agent(p) = message.from {
            assert!(m.party(p).is_some());
        }
    }
    for pair in &saved.pairs {
        assert!(pair.a < pair.b && m.party(pair.a).is_some() && m.party(pair.b).is_some());
    }
    let open: Vec<_> = m.open_parties().map(|p| p.terminal).collect();
    let distinct: BTreeSet<_> = open.iter().collect();
    assert!(!open.contains(&None) && distinct.len() == open.len());
    let mut restored = saved.clone();
    for message in &mut restored.messages {
        if message.state == Delivery::NotSent {
            message.state = Delivery::Failed(Undelivered::UserStopped);
        }
    }
    assert_eq!(Mailbox::restore(saved, 3).saved(), restored);
}
