//! Reading, replying, discarding and failed wakes.

use super::*;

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
