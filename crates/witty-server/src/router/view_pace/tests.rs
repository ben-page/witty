use super::*;

const PACE: Duration = Duration::from_millis(16);
const NONE: [u32; 0] = [];

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn due_keys(pace: &mut ViewPace<u32>, now: Instant) -> Vec<u32> {
    let mut out = Vec::new();
    pace.due(now, &mut out);
    out
}

#[test]
fn the_first_offer_after_a_quiet_interval_sends_now() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    assert_eq!(pace.offer(1, t0), Offer::SendNow);
    assert_eq!(pace.deadline(), None);
    assert!(!pace.is_pending(1));
}

#[test]
fn offers_inside_the_interval_wait_for_its_end() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    assert_eq!(pace.offer(1, t0), Offer::SendNow);
    assert_eq!(pace.offer(1, t0 + ms(1)), Offer::Pending);
    assert_eq!(pace.offer(1, t0 + ms(15)), Offer::Pending);
    assert!(pace.is_pending(1));
    assert_eq!(pace.deadline(), Some(t0 + ms(16)));
    assert_eq!(due_keys(&mut pace, t0 + ms(15)), NONE);
    assert_eq!(due_keys(&mut pace, t0 + ms(16)), vec![1]);
    assert_eq!(due_keys(&mut pace, t0 + ms(16)), NONE);
    assert!(!pace.is_pending(1));
}

#[test]
fn a_flushed_key_starts_a_new_interval() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    pace.offer(1, t0);
    pace.offer(1, t0 + ms(1));
    assert_eq!(due_keys(&mut pace, t0 + ms(16)), vec![1]);
    assert_eq!(pace.offer(1, t0 + ms(17)), Offer::Pending);
    assert_eq!(pace.deadline(), Some(t0 + ms(32)));
}

#[test]
fn an_offer_after_the_interval_sends_now_again() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    pace.offer(1, t0);
    assert_eq!(pace.offer(1, t0 + ms(16)), Offer::SendNow);
}

#[test]
fn an_immediate_send_clears_the_pending_mark() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    pace.offer(1, t0);
    assert_eq!(pace.offer(1, t0 + ms(2)), Offer::Pending);
    pace.sent(1, t0 + ms(3));
    assert!(!pace.is_pending(1));
    assert_eq!(pace.deadline(), None);
    assert_eq!(due_keys(&mut pace, t0 + ms(16)), NONE);
    assert_eq!(pace.offer(1, t0 + ms(4)), Offer::Pending);
    assert_eq!(pace.deadline(), Some(t0 + ms(19)));
}

#[test]
fn keys_are_paced_apart() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    pace.offer(1, t0);
    pace.offer(2, t0 + ms(5));
    assert_eq!(pace.offer(1, t0 + ms(6)), Offer::Pending);
    assert_eq!(pace.offer(2, t0 + ms(7)), Offer::Pending);
    assert_eq!(pace.deadline(), Some(t0 + ms(16)));
    assert_eq!(due_keys(&mut pace, t0 + ms(17)), vec![1]);
    assert!(pace.is_pending(2));
    assert_eq!(pace.deadline(), Some(t0 + ms(21)));
    assert_eq!(due_keys(&mut pace, t0 + ms(21)), vec![2]);
}

#[test]
fn take_all_returns_every_pending_key() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    for key in [1, 2, 3] {
        pace.offer(key, t0);
    }
    pace.offer(1, t0 + ms(1));
    pace.offer(3, t0 + ms(1));
    let mut out = Vec::new();
    pace.take_all(t0 + ms(2), &mut out);
    out.sort_unstable();
    assert_eq!(out, vec![1, 3]);
    assert_eq!(pace.deadline(), None);
    assert!(!pace.is_pending(1));
}

#[test]
fn take_all_starts_each_taken_keys_interval() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    pace.offer(1, t0);
    pace.offer(2, t0);
    pace.offer(1, t0 + ms(1));
    let mut out = Vec::new();
    pace.take_all(t0 + ms(5), &mut out);
    assert_eq!(out, vec![1]);
    assert_eq!(
        pace.offer(1, t0 + ms(6)),
        Offer::Pending,
        "a taken key was not sent"
    );
    assert_eq!(pace.deadline(), Some(t0 + ms(21)));
    assert_eq!(
        pace.offer(2, t0 + ms(16)),
        Offer::SendNow,
        "a key not taken was stamped"
    );
}

#[test]
fn take_due_takes_a_key_once_its_interval_ended() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    assert!(!pace.take_due(1, t0), "a key never offered");
    pace.offer(1, t0);
    assert!(!pace.take_due(1, t0 + ms(1)), "a key sent, not pending");
    pace.offer(1, t0 + ms(2));
    assert!(!pace.take_due(1, t0 + ms(15)), "inside the interval");
    assert!(pace.is_pending(1), "taking too early cleared the mark");
    assert!(pace.take_due(1, t0 + ms(16)), "the interval's end");
    assert!(!pace.is_pending(1));
    assert_eq!(pace.deadline(), None);
    assert!(!pace.take_due(1, t0 + ms(16)), "taken twice");
    assert_eq!(
        pace.offer(1, t0 + ms(17)),
        Offer::Pending,
        "the taken key's interval did not start at the take"
    );
    assert_eq!(pace.deadline(), Some(t0 + ms(32)));
}

#[test]
fn take_due_leaves_other_keys_alone() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    pace.offer(1, t0);
    pace.offer(2, t0);
    pace.offer(1, t0 + ms(1));
    pace.offer(2, t0 + ms(1));
    assert!(pace.take_due(1, t0 + ms(16)));
    assert!(pace.is_pending(2));
    assert_eq!(due_keys(&mut pace, t0 + ms(16)), vec![2]);
}

#[test]
fn forget_drops_a_pending_key() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    pace.offer(1, t0);
    pace.offer(1, t0 + ms(1));
    pace.forget(1);
    assert!(!pace.is_pending(1));
    assert_eq!(pace.deadline(), None);
    assert_eq!(due_keys(&mut pace, t0 + ms(16)), NONE);
    assert_eq!(pace.offer(1, t0 + ms(2)), Offer::SendNow);
}

#[test]
fn a_clock_that_does_not_advance_sends_once() {
    let t0 = Instant::now();
    let mut pace = ViewPace::new(PACE);
    let sends = (0..1000)
        .filter(|_| pace.offer(1, t0) == Offer::SendNow)
        .count();
    assert_eq!(sends, 1);
    assert_eq!(due_keys(&mut pace, t0 + ms(16)), vec![1]);
}
