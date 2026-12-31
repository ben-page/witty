//! When a notice is due.

use super::*;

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
    m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW);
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
    m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW);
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
    m.agent_seen(seen(2, "Price API", 102, "s-b"), NOW);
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
