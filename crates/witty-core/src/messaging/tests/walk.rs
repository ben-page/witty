//! The invariants through a long mixed run.

use super::*;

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
