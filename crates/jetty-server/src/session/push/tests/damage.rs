use super::*;

#[test]
fn only_the_primary_takes_the_damage() {
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    let t = TerminalId::from(1);
    let mut s = scratch();
    let (mut full, mut seen) = (false, None);
    let now = Instant::now();
    // Whatever a new terminal starts with is taken.
    let _ = snapshot(
        lock(&state),
        t,
        (&mut full, &mut seen, true, &[]),
        1,
        now,
        &mut s,
    );
    state.with(|s| s.feed(b"hi", now, &mut EventBatch::new()));

    // A session that is not the consumer: every row, damage left alone.
    let u = snapshot(
        lock(&state),
        t,
        (&mut full, &mut seen, false, &[]),
        2,
        now,
        &mut s,
    )
    .expect("an update");
    assert!(u.full);
    assert_eq!(u.changed.len(), 3);
    // The consumer still finds it, and takes it.
    let u = snapshot(
        lock(&state),
        t,
        (&mut full, &mut seen, true, &[]),
        3,
        now,
        &mut s,
    )
    .expect("damage left");
    assert!(!u.full && !u.changed.is_empty(), "{u:?}");
    assert!(
        snapshot(
            lock(&state),
            t,
            (&mut full, &mut seen, true, &[]),
            4,
            now,
            &mut s
        )
        .is_none()
    );
}

#[test]
fn a_second_session_sees_an_expired_update_that_began_another() {
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    let t = TerminalId::from(1);
    let mut s = scratch();
    // Every time is fixed: the program's feeds and the snapshots read the same clock values.
    let base = Instant::now();
    let at = |ms: u64| base + Duration::from_millis(ms);
    let (mut consumer_full, mut consumer_seen) = (false, None);
    let (mut full, mut seen) = (false, None);
    let _ = snapshot(
        lock(&state),
        t,
        (&mut consumer_full, &mut consumer_seen, true, &[]),
        1,
        at(0),
        &mut s,
    );
    state.with(|s| s.feed(b"ab\x1b[?2026hX", at(3000), &mut EventBatch::new()));
    assert!(
        snapshot(
            lock(&state),
            t,
            (&mut full, &mut seen, false, &[]),
            2,
            at(3000),
            &mut s
        )
        .is_none(),
        "held: the second session keeps its frame"
    );
    // The hold expires at a feed whose bytes end it and begin another.
    state.with(|s| s.feed(b"\x1b[?2026lY\x1b[?2026h", at(4500), &mut EventBatch::new()));
    assert!(
        state
            .with(|s| s.sync_deadline())
            .is_some_and(|d| d > at(4500))
    );
    // The consumer takes the frame the expired hold owed.
    assert!(
        snapshot(
            lock(&state),
            t,
            (&mut consumer_full, &mut consumer_seen, true, &[]),
            3,
            at(4500),
            &mut s
        )
        .is_some()
    );
    let u = snapshot(
        lock(&state),
        t,
        (&mut full, &mut seen, false, &[]),
        4,
        at(4500),
        &mut s,
    )
    .expect("the released frame");
    assert!(u.full);
    assert!(
        snapshot(
            lock(&state),
            t,
            (&mut full, &mut seen, false, &[]),
            5,
            at(4500),
            &mut s
        )
        .is_none(),
        "no further release: the new update keeps the frame"
    );
}
