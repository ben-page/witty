//! Saving, restoring and damaged files.

use super::*;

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
    want.messages.last_mut().unwrap().state = Delivery::Failed(Undelivered::Unanswered);
    assert_eq!(m.saved(), want);
    assert_eq!(Mailbox::restore(want.clone(), 6).saved(), want);
    assert_eq!(state(&m, held), Delivery::Failed(Undelivered::Unanswered));
    assert!(m.answer(q.id, Answer::Continue, NOW).is_err());
    m.keep_terminals(|_| true);
    assert_eq!(m.saved(), want);
    for (t, name, pid, s) in [
        (1, "Dashboards", 101, "s-a"),
        (2, "Price API", 102, "s-b"),
        (3, "Tags", 103, "s-c"),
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
                m.agent_seen(seen(2, "Price API", 0, ""), NOW);
            }
            for &(pid, session) in order {
                m.agent_seen(seen(2, "Price API", pid, session), NOW);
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
    assert_eq!(m.agent_seen(seen(5, "Price API", 500, "s-b"), NOW), b);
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
    m.agent_seen(seen(3, "Tags", 103, "s-c"), NOW);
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
        let a = m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
        let b = m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW);
        let id = sent(&mut m, a, b);
        let saved = m.saved();
        assert_eq!(saved.messages.len(), 1);
        let again = Mailbox::restore(saved.clone(), 6);
        assert_eq!(again.saved(), saved, "last id {last}");
        assert!(again.message(id).is_some());
    }
}

/// The copy may be older than a No, of a pair that wrote little when it was made, or of an agent it does not know.
#[test]
fn after_an_older_copy_every_pair_asks_first() {
    let (mut m, a, b, c) = three();
    sent(&mut m, a, b);
    m.set_pair_stopped(b, c, true);
    let mut m = Mailbox::restore(m.saved(), 6);
    m.ask_every_pair();
    // Saved like this even if no agent is seen before the next restart.
    assert!(m.saved().pairs.iter().all(Pair::answer_may_be_lost));
    m.keep_terminals(|_| true);
    m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW);
    m.agent_seen(seen(3, "Tags", 103, "s-c"), NOW);
    let d = m.agent_seen(seen(4, "Theme", 104, "s-d"), NOW);
    assert_eq!(send(&mut m, b, c), Err(SendError::PairStopped));
    for (from, to) in [(a, b), (c, a), (a, d), (d, b), (c, d)] {
        let q = asked(&mut m, from, to);
        assert_eq!(
            m.answer(q.id, Answer::Withdrawn(Withdrawal::Unanswered), NOW),
            Ok(None)
        );
    }
    // What is saved from here on says the same.
    let mut again = Mailbox::restore(m.saved(), 6);
    again.keep_terminals(|_| true);
    again.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    again.agent_seen(seen(4, "Theme", 104, "s-d"), NOW);
    asked(&mut again, a, d);

    // Once the user has taken part, the pair has its count as any other, whatever is seen of its agents.
    let q = asked(&mut m, a, b);
    assert!(m.answer(q.id, Answer::Continue, NOW).is_ok());
    m.user_typed(term(4), true, NOW);
    m.agent_seen(seen(4, "Music 2", 104, "s-d"), NOW);
    m.agent_seen(seen(1, "Dashboards 2", 101, "s-a"), NOW);
    for (from, to) in [(a, b), (b, a), (a, d), (d, b), (c, d)] {
        sent(&mut m, from, to);
    }
}

/// A limit that the user raises lets a pair at its limit go on, but not one whose last answer may be lost.
#[test]
fn a_raised_limit_does_not_lift_what_an_older_copy_asks() {
    let (mut m, a, b, c) = three();
    sent(&mut m, a, b);
    let mut m = Mailbox::restore(m.saved(), 6);
    m.ask_every_pair();
    m.keep_terminals(|_| true);
    for (t, name, pid, session) in [
        (1, "Dashboards", 101, "s-a"),
        (2, "Price API", 102, "s-b"),
        (3, "Tags", 103, "s-c"),
    ] {
        m.agent_seen(seen(t, name, pid, session), NOW);
    }
    m.set_pause_after(50);
    // The first pair was restored, the others were seen only later.
    for (from, to) in [(a, b), (a, c), (c, b)] {
        let q = asked(&mut m, from, to);
        assert_eq!(
            m.answer(q.id, Answer::Withdrawn(Withdrawal::Unanswered), NOW),
            Ok(None)
        );
    }

    let mut again = Mailbox::restore(m.saved(), 50);
    again.keep_terminals(|_| true);
    again.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    again.agent_seen(seen(2, "Price API", 102, "s-b"), NOW);
    again.agent_seen(seen(3, "Tags", 103, "s-c"), NOW);
    for (from, to) in [(a, b), (a, c)] {
        let q = asked(&mut again, from, to);
        assert_eq!(
            again.answer(q.id, Answer::Withdrawn(Withdrawal::Unanswered), NOW),
            Ok(None)
        );
    }

    let q = asked(&mut m, a, b);
    assert!(m.answer(q.id, Answer::Continue, NOW).is_ok());
    sent(&mut m, b, a);
    m.user_typed(term(3), true, NOW);
    sent(&mut m, a, c);
    sent(&mut m, c, b);
}

/// Who made the last save matters to the server that takes over alone: a mailbox restored from it goes on as any other.
#[test]
fn a_mailbox_that_was_handed_over_asks_nobody_and_forgets_it() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    let plain = m.saved();
    assert_eq!(plain.handed_over_by, None);
    let handed_over = SavedMailbox {
        handed_over_by: Some(AgentProcess {
            pid: 77,
            start_ticks: 7,
        }),
        ..plain.clone()
    };
    let mut m = Mailbox::restore(handed_over, 6);
    assert_eq!(m.saved(), plain);
    m.keep_terminals(|_| true);
    m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
    m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW);
    sent(&mut m, a, b);
}

/// An agent is seen before its session is known: what it is asked for holds once it turns out to be a known one.
#[test]
fn an_agent_that_is_found_again_after_an_older_copy_still_asks_first() {
    let (mut m, a, b, _) = three();
    sent(&mut m, a, b);
    let mut m = Mailbox::restore(m.saved(), 6);
    m.ask_every_pair();
    m.keep_terminals(|_| false);
    m.agent_seen(seen(1, "Dashboards", 201, ""), NOW);
    m.agent_seen(seen(2, "Price API", 202, ""), NOW);
    assert_eq!(m.agent_seen(seen(1, "Dashboards", 201, "s-a"), NOW), a);
    let c = m.agent_seen(seen(3, "Tags", 203, "s-c"), NOW);
    // What the user allows an agent holds as well.
    m.user_typed(term(2), true, NOW);
    assert_eq!(m.agent_seen(seen(2, "Price API", 202, "s-b"), NOW), b);
    asked(&mut m, a, b);
    sent(&mut m, b, c);
}

#[test]
fn an_empty_file_restores_an_empty_mailbox() {
    let mut m = Mailbox::restore(SavedMailbox::default(), 6);
    m.keep_terminals(|_| true);
    m.agent_left(term(1));
    m.terminal_closed(term(1), NOW);
    m.user_typed(term(1), true, NOW);
    m.wake_failed(PartyId::from(1), &[MessageId::from(1)], "x", NOW);
    m.set_pair_stopped(PartyId::from(1), PartyId::from(2), true);
    m.set_enabled(PartyId::from(1), false);
    assert_eq!(m.saved(), SavedMailbox::default());
}
