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
    m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
}

#[test]
fn a_withdrawn_question_asks_again() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    let held = newest(&m).id;
    assert_eq!(
        m.answer(q.id, Answer::Withdrawn(Withdrawal::Unanswered), NOW),
        Ok(None)
    );
    assert_eq!(state(&m, held), Delivery::Failed(Undelivered::Unanswered));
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
    m.answer(q.id, Answer::Withdrawn(Withdrawal::Unanswered), NOW)
        .unwrap();
    sent(&mut m, a, b);
}

#[test]
fn a_pair_at_its_limit_goes_on_when_the_limit_is_raised() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    assert!(!m.pairs().any(Pair::answer_may_be_lost));
    m.answer(q.id, Answer::Withdrawn(Withdrawal::Unanswered), NOW)
        .unwrap();
    m.set_pause_after(50);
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
            m.agent_seen(seen(1, "Dashboards", 301, "s-a"), NOW);
        }),
        ("a new process, session unknown", |m| {
            m.agent_seen(seen(1, "Dashboards", 301, ""), NOW);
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
            Delivery::Failed(Undelivered::AgentExited),
            "{label}"
        );
        // An agent that only left can still have its dialog on screen; the others can't.
        let late = m.answer(q.id, Answer::Continue, NOW);
        let left = label == "exits";
        let want = [SendError::UnknownMessage, SendError::TooLate][usize::from(left)].clone();
        assert_eq!(late, Err(want), "{label}");
        // Back again: Enter counts, and nobody is told that the user is being asked.
        assert_eq!(m.agent_seen(seen(1, "Dashboards", 301, "s-a"), NOW), a);
        assert_eq!(m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW), b);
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
    m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    let new = m.agent_seen(seen(2, "Price API", 0, "s-new"), NOW);
    m.read(a);
    six(&mut m, new, a);
    let q = asked(&mut m, new, a);
    assert_eq!(m.agent_seen(seen(2, "Price API", 102, "s-new"), NOW), b);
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
    assert_eq!(m.agent_seen(seen(2, "Price API", 202, "s-b"), NOW), b);
    let open: Vec<_> = m.questions().map(|q| (q.id, q.from, q.to)).collect();
    assert_eq!(open, [(first.id, a, b)]);
    assert_ne!(first.id, second.id);
    assert_eq!(state(&m, held), Delivery::Failed(Undelivered::Unanswered));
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

/// Only the user's own decision reads as one.
#[test]
fn a_withdrawn_question_says_why_its_message_failed() {
    for (why, state_then) in [
        (Withdrawal::AgentExited, Undelivered::AgentExited),
        (Withdrawal::TurnedOff, Undelivered::UserStopped),
        (Withdrawal::Unanswered, Undelivered::Unanswered),
    ] {
        let (mut m, a, b, _) = three();
        six(&mut m, a, b);
        let q = asked(&mut m, a, b);
        let held = newest(&m).id;
        assert_eq!(m.answer(q.id, Answer::Withdrawn(why), NOW), Ok(None));
        assert_eq!(state(&m, held), Delivery::Failed(state_then));
        asked(&mut m, a, b);
    }
}

/// `Dashboards`, already stopped with `Tags`, has a dialog about `Price API` on screen. Its terminal
/// stops being seen for a moment, so the held message fails.
fn dialog_without_its_message() -> (Mailbox, [PartyId; 3], QuestionId) {
    let (mut m, a, b, c) = three();
    six(&mut m, a, c);
    let q = asked(&mut m, a, c);
    m.answer(q.id, Answer::Stop, NOW).unwrap();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    let held = newest(&m).id;
    m.agent_left(term(1));
    assert_eq!(state(&m, held), Delivery::Failed(Undelivered::AgentExited));
    assert_eq!(m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW), a);
    assert_eq!(m.questions().count(), 0);
    (m, [a, b, c], q.id)
}

#[test]
fn no_in_a_dialog_whose_message_failed_still_stops_the_pair() {
    let (mut m, [a, b, c], q) = dialog_without_its_message();
    m.user_typed(term(1), true, NOW);
    assert_eq!(m.answer(q, Answer::Stop, NOW), Ok(None));
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
    assert_eq!(send(&mut m, b, a), Err(SendError::PairStopped));
    assert_eq!(send(&mut m, a, c), Err(SendError::PairStopped));
    // The dialog has gone: this Enter is meant for the agent.
    m.user_typed(term(1), true, NOW);
    sent(&mut m, a, b);
    sent(&mut m, a, c);
}

#[test]
fn no_given_while_the_agent_is_not_seen_stops_the_pair() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    m.agent_left(term(1));
    assert_eq!(m.answer(q.id, Answer::Stop, NOW), Ok(None));
    m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
}

#[test]
fn no_in_a_dialog_that_a_join_made_redundant_stops_the_joined_pair() {
    let (mut m, a, b, c) = three();
    six(&mut m, a, b);
    let first = asked(&mut m, a, b);
    m.agent_left(term(2));
    let new = m.agent_seen(seen(2, "Claude", 202, ""), NOW);
    six(&mut m, new, c);
    let q = asked(&mut m, new, c);
    m.answer(q.id, Answer::Stop, NOW).unwrap();
    six(&mut m, new, a);
    let second = asked(&mut m, new, a);
    assert_eq!(m.agent_seen(seen(2, "Price API", 202, "s-b"), NOW), b);
    assert_eq!(m.questions().map(|q| q.id).collect::<Vec<_>>(), [first.id]);

    m.user_typed(term(2), true, NOW);
    assert_eq!(m.answer(second.id, Answer::Stop, NOW), Ok(None));
    m.answer(first.id, Answer::Withdrawn(Withdrawal::Unanswered), NOW)
        .unwrap();
    assert_eq!(send(&mut m, b, a), Err(SendError::PairStopped));
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
    assert_eq!(send(&mut m, b, c), Err(SendError::PairStopped));
}

#[test]
fn a_late_yes_sends_nothing_and_the_next_send_asks() {
    let (mut m, [a, b, c], q) = dialog_without_its_message();
    let before = m.messages().to_vec();
    let refused = m.answer(q, Answer::Continue, NOW);
    assert_eq!(refused, Err(SendError::TooLate));
    assert!(refused.unwrap_err().to_string().contains("Send it again"));
    assert_eq!(m.messages(), before);
    asked(&mut m, a, b);
    assert_eq!(send(&mut m, a, c), Err(SendError::PairStopped));
}

#[test]
fn a_late_withdrawal_clears_the_dialog() {
    let (mut m, [a, b, c], q) = dialog_without_its_message();
    assert_eq!(
        m.answer(q, Answer::Withdrawn(Withdrawal::Unanswered), NOW),
        Ok(None)
    );
    assert_eq!(
        m.answer(q, Answer::Withdrawn(Withdrawal::Unanswered), NOW),
        Err(SendError::UnknownMessage)
    );
    let again = asked(&mut m, a, b);
    m.answer(again.id, Answer::Withdrawn(Withdrawal::Unanswered), NOW)
        .unwrap();
    m.user_typed(term(1), true, NOW);
    sent(&mut m, a, b);
    sent(&mut m, a, c);
}

#[test]
fn a_dialog_whose_message_failed_does_not_block_a_new_question() {
    let (mut m, [a, b, c], old) = dialog_without_its_message();
    let new = asked(&mut m, b, a);
    assert_eq!(send(&mut m, a, b), Err(SendError::AlreadyAsking));
    m.answer(new.id, Answer::Continue, NOW).unwrap().unwrap();
    // The old one is still on screen.
    m.user_typed(term(1), true, NOW);
    assert_eq!(send(&mut m, a, c), Err(SendError::PairStopped));
    m.answer(old, Answer::Stop, NOW).unwrap();
    assert_eq!(send(&mut m, b, a), Err(SendError::PairStopped));
}

#[test]
fn a_dialog_goes_with_its_process() {
    type Step = fn(&mut Mailbox);
    let ends: [(&str, Step); 4] = [
        ("another process of the session", |m| {
            m.agent_seen(seen(1, "Dashboards", 301, "s-a"), NOW);
        }),
        ("another process, then its session", |m| {
            m.agent_seen(seen(1, "Dashboards", 301, ""), NOW);
            m.agent_seen(seen(1, "Dashboards", 301, "s-a"), NOW);
        }),
        ("the session in another terminal", |m| {
            m.agent_left(term(1));
            m.agent_seen(seen(7, "Dashboards", 0, "s-a"), NOW);
        }),
        ("the terminal closes", |m| {
            m.terminal_closed(term(1), NOW);
            m.agent_seen(seen(1, "Dashboards", 301, "s-a"), NOW);
        }),
    ];
    for (label, end) in ends {
        let (mut m, [a, b, c], q) = dialog_without_its_message();
        end(&mut m);
        let t = m.party(a).unwrap().terminal.unwrap();
        m.user_typed(t, true, NOW);
        sent(&mut m, a, b);
        sent(&mut m, a, c);
        assert_eq!(
            m.answer(q, Answer::Stop, NOW),
            Err(SendError::UnknownMessage),
            "{label}"
        );
    }
}

#[test]
fn a_dialog_stays_while_its_process_may_still_run() {
    let orders: [&[(u32, &str)]; 3] = [
        &[(0, ""), (101, "s-a")],
        &[(0, "s-a")],
        // `/clear`: the same process in a new session.
        &[(101, "s-new")],
    ];
    for order in orders {
        let (mut m, [a, b, c], q) = dialog_without_its_message();
        m.agent_left(term(1));
        for &(pid, session) in order {
            m.agent_seen(seen(1, "Dashboards", pid, session), NOW);
            m.user_typed(term(1), true, NOW);
        }
        assert_eq!(m.answer(q, Answer::Stop, NOW), Ok(None), "{order:?}");
        assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped), "{order:?}");
        assert_eq!(send(&mut m, a, c), Err(SendError::PairStopped), "{order:?}");
    }
}

#[test]
fn a_dialog_follows_its_process_when_its_session_also_runs_elsewhere() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    m.agent_seen(seen(9, "Dashboards", 109, "s-a"), NOW);
    let q = asked(&mut m, a, b);
    m.agent_left(term(1));
    assert_eq!(m.party_at(term(9)).unwrap().id, a, "joined to its twin");
    let back = m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    assert_ne!(back, a);
    m.answer(q.id, Answer::Stop, NOW).unwrap();
    assert_eq!(send(&mut m, back, b), Err(SendError::PairStopped));
}

#[test]
fn a_dialog_stays_when_the_twin_of_its_agent_exits_and_returns() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    m.agent_seen(seen(9, "Dashboards", 109, "s-a"), NOW);
    let q = asked(&mut m, a, b);
    m.agent_left(term(1));
    m.agent_left(term(9));
    m.agent_seen(seen(9, "Dashboards", 209, "s-a"), NOW);
    let back = m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    m.answer(q.id, Answer::Stop, NOW).unwrap();
    assert_eq!(send(&mut m, back, b), Err(SendError::PairStopped));
}

#[test]
fn a_stop_after_the_held_message_and_its_receiver_went_outlives_both() {
    let (mut m, [a, b, c], q) = dialog_without_its_message();
    let d = m.agent_seen(seen(4, "Four", 104, "s-d"), NOW);
    m.terminal_closed(term(2), NOW);
    for _ in 0..MAX_KEPT_MESSAGES {
        m.user_typed(term(3), true, NOW);
        sent(&mut m, c, d);
        m.read(d);
    }
    assert!(m.messages().iter().all(|m| m.to == d));
    m.answer(q, Answer::Stop, NOW).unwrap();
    assert_eq!(m.agent_seen(seen(5, "Price API", 502, "s-b"), NOW), b);
    assert_eq!(send(&mut m, a, b), Err(SendError::PairStopped));
}

#[test]
fn late_dialogs_do_not_pile_up() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let mut asked_ids = Vec::new();
    for _ in 0..30 {
        asked_ids.push(asked(&mut m, a, b).id);
        m.agent_left(term(1));
        m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    }
    let held = asked(&mut m, a, b);
    assert_eq!(m.dialogs.len(), 21, "20 late ones and the open one");
    assert_eq!(
        m.answer(asked_ids[9], Answer::Stop, NOW),
        Err(SendError::UnknownMessage),
        "the oldest go first"
    );
    m.user_typed(term(1), true, NOW);
    assert_eq!(m.pairs().next().unwrap().count, 6, "still ignored");
    assert!(m.answer(held.id, Answer::Continue, NOW).unwrap().is_some());
    m.terminal_closed(term(1), NOW);
    assert!(m.dialogs.is_empty());
}

#[test]
fn no_dialog_is_remembered_after_a_restore() {
    let (mut m, a, b, _) = three();
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    let mut m = Mailbox::restore(m.saved(), 6);
    m.keep_terminals(|_| true);
    m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW);
    assert_eq!(
        m.answer(q.id, Answer::Stop, NOW),
        Err(SendError::UnknownMessage)
    );
    let again = asked(&mut m, a, b);
    m.answer(again.id, Answer::Withdrawn(Withdrawal::Unanswered), NOW)
        .unwrap();
    m.user_typed(term(1), true, NOW);
    sent(&mut m, a, b);
}

#[test]
fn a_key_says_whether_there_is_something_to_save() {
    let (mut m, a, b, _) = three();
    let saves = |m: &mut Mailbox, t, enter| {
        let before = m.saved();
        let changed = m.user_typed(term(t), enter, NOW);
        assert_eq!(changed, m.saved() != before);
        changed
    };
    assert!(!saves(&mut m, 1, true), "nothing was counted");
    six(&mut m, a, b);
    assert!(!saves(&mut m, 1, false), "not Enter");
    assert!(!saves(&mut m, 9, true), "no agent there");
    assert!(saves(&mut m, 1, true), "the count starts again");
    assert!(!saves(&mut m, 1, true), "it was 0 already");
    six(&mut m, a, b);
    let q = asked(&mut m, a, b);
    assert!(!saves(&mut m, 1, true), "it belongs to the dialog");
    m.answer(q.id, Answer::Stop, NOW).unwrap();
    assert!(saves(&mut m, 1, true), "the stop is lifted");
}
