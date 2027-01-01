//! Following an agent, joining two that are one, and dropping those that went.

use super::*;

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
    assert_eq!(m.agent_seen(seen(2, "Price API", 102, ""), NOW), b);
    assert_eq!(m.party(b).unwrap().session, Some(sid("s-b")));
}

/// Its session goes on in terminal 9 while it shows none. In a terminal that is gone it has exited, so that one is it.
#[test]
fn a_session_that_is_only_remembered_takes_no_mail_from_an_agent_that_may_still_run() {
    for (restored, live) in [(false, true), (true, true), (true, false)] {
        let (mut m, a, b, _) = three();
        m.agent_seen(seen(2, "Price API", 102, ""), NOW);
        let id = sent(&mut m, a, b);
        assert_eq!(m.due_notices(NOW, |_| true), [b]);
        if restored {
            m = Mailbox::restore(m.saved(), 6);
            m.keep_terminals(|t| live || t != term(2));
        }
        let other = m.agent_seen(seen(9, "Price API", 209, "s-b"), NOW);
        assert_eq!(other == b, !live, "restored: {restored}");
        if !live {
            assert_eq!(ids(&m.read(b)), [id]);
            continue;
        }
        assert_eq!(m.read(other), []);
        assert_eq!(m.party(b).unwrap().session, None);
        assert_eq!(state(&m, id), Delivery::Waiting, "the notice went there");
        // Without one of its own it does not fall back to it, and the other exits with it.
        assert_eq!(m.agent_seen(seen(2, "Price API", 102, ""), NOW), b);
        m.agent_left(term(9));
        assert_eq!(m.agent_seen(seen(2, "Price API", 102, "s-new"), NOW), b);
        assert_eq!(ids(&m.read(b)), [id]);
    }
}

#[test]
fn the_same_session_in_another_terminal_gets_its_mail() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    assert_eq!(m.due_notices(NOW, |_| true), [b]);
    m.agent_left(term(2));
    assert_eq!(m.agent_seen(seen(9, "Price API", 209, "s-b"), NOW), b);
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
    assert_eq!(m.agent_seen(seen(2, "Price API", 202, "s-b"), NOW), b);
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
            assert_eq!(m.asked_about(q.id), Some((a, b)));
            assert_eq!(send(&mut m, b, a), Err(SendError::AlreadyAsking));
            // Its message fails with the sender's exit, and the dialog can still be there.
            m.agent_left(term(1));
            assert_eq!(m.questions().count(), 0);
            assert_eq!(m.asked_about(q.id), Some((a, b)));
            m.agent_seen(seen(1, "Claude", 101, "s-a"), NOW);
            m.answer(q.id, Answer::Withdrawn(Withdrawal::Unanswered), NOW)
                .unwrap();
            assert_eq!(m.asked_about(q.id), None);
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

#[test]
fn an_agent_seen_before_its_process_and_session_is_the_same_agent() {
    for order in ORDERS {
        let (mut m, a, b, _) = three();
        let old = sent(&mut m, a, b);
        let mut m = Mailbox::restore(m.saved(), 6);
        m.keep_terminals(|_| true);
        m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
        let new = m.agent_seen(seen(2, "Price API", 0, ""), NOW);
        assert_ne!(new, b);
        let mut mail = vec![old];
        mail.extend((0..5).map(|_| sent(&mut m, a, new)));
        m.set_pair_stopped(a, new, true);
        for &(pid, session) in order {
            assert_eq!(
                m.agent_seen(seen(2, "Price API", pid, session), NOW),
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
        assert_eq!(m.agent_seen(seen(2, "Price API", 102, session), NOW), b);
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
            m.agent_seen(seen(2, "Price API", pid, session), NOW);
        }
        assert_eq!(state(&m, id), Delivery::Waiting, "{order:?}");
        assert_eq!(m.due_notices(NOW, |_| true), [b], "{order:?}");
        m.agent_seen(seen(2, "Price API", 202, "s-b"), NOW);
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
    assert_eq!(m.agent_seen(seen(3, "Price API", 103, "s-b"), NOW), b);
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
    assert_eq!(m.agent_seen(seen(3, "Price API", 103, "s-b"), NOW), b);
    assert_eq!(m.questions().count(), 0, "no one is left to ask about");
    assert_eq!(m.pairs().count(), 0);
    assert_eq!(m.reply(b, id, "x".into(), NOW), Err(SendError::ToSelf));
}

#[test]
fn one_session_open_twice_is_never_guessed() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    assert_eq!(m.party_of_session(&claude(), &sid("s-b")).unwrap().id, b);
    let twin = m.agent_seen(seen(9, "Price API", 209, "s-b"), NOW);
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
            let a = m.agent_seen(seen(1, "Dashboards", 101, "s-a"), NOW);
            // The one that goes is the older of the two, or the newer.
            let (goes, stays) = if goes_first {
                let goes = m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW);
                (goes, m.agent_seen(seen(9, "Price API", 109, "s-b"), NOW))
            } else {
                let stays = m.agent_seen(seen(9, "Price API", 109, "s-b"), NOW);
                (m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW), stays)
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
            seen(t, "Price API", 100 + u32::try_from(t).unwrap(), "s-b"),
            NOW,
        );
    }
    m.agent_left(term(2));
    assert!(!m.is_open(b), "either of two could be meant");
    // The one in terminal 8 goes on with another session.
    m.agent_seen(seen(8, "Price API", 108, "s-8"), NOW);
    assert_eq!(m.party_at(term(9)).unwrap().id, b);
    assert_eq!(ids(&m.read(b)), [id]);
}

#[test]
fn a_twin_keeps_its_own_terminals_choice() {
    let (mut m, _, b, _) = three();
    m.agent_seen(seen(9, "Price API", 109, "s-b"), NOW);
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
            assert_eq!(m.agent_seen(seen(5, "Price API", 501, "s-b"), NOW), b);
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
fn an_off_outlives_the_messages() {
    let (mut m, a, b, c) = three();
    sent(&mut m, a, b);
    m.read(b);
    m.set_enabled(b, false);
    m.terminal_closed(term(2), NOW);
    push_out(&mut m, a, c);
    assert!(m.messages().iter().all(|m| m.to == c));
    assert_eq!(m.agent_seen(seen(12, "Price API", 302, "s-b"), NOW), b);
    assert_eq!(send(&mut m, a, b), Err(SendError::TurnedOff));
}

/// Being off counts as one more stop: the agents for which the user decided the least go first, the oldest of them
/// before the others.
#[test]
fn departed_agents_that_are_off_share_the_room_with_the_stopped_ones() {
    let (mut m, a, b, _) = three();
    let mut departed = Vec::new();
    for i in 0..203 {
        let p = m.agent_seen(seen(100 + i, "Gone", 0, &format!("s-gone-{i}")), NOW);
        if i == 0 {
            m.set_pair_stopped(p, a, true);
        }
        if i == 1 {
            m.set_pair_stopped(p, a, true);
            m.set_pair_stopped(p, b, true);
        }
        if i != 1 {
            m.set_enabled(p, false);
        }
        m.terminal_closed(term(100 + i), NOW);
        departed.push(p);
    }
    let kept: Vec<PartyId> = departed
        .iter()
        .copied()
        .filter(|p| m.party(*p).is_some())
        .collect();
    let expected = [&departed[..2], &departed[5..]].concat();
    assert_eq!(kept, expected);
    let saved = m.saved();
    assert_eq!(Mailbox::restore(saved.clone(), 6).saved(), saved);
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
