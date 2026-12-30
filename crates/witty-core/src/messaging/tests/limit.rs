//! The limit of a pair, its question and its stops.

use super::*;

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
