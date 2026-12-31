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
        (&mut full, &mut seen, true, &[], None, &[]),
        1,
        now,
        &mut s,
    );
    state.with(|s| s.feed(b"hi", now, &mut EventBatch::new()));

    // A session that is not the consumer: every row, damage left alone.
    let u = snapshot(
        lock(&state),
        t,
        (&mut full, &mut seen, false, &[], None, &[]),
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
        (&mut full, &mut seen, true, &[], None, &[]),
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
            (&mut full, &mut seen, true, &[], None, &[]),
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
        (&mut consumer_full, &mut consumer_seen, true, &[], None, &[]),
        1,
        at(0),
        &mut s,
    );
    state.with(|s| s.feed(b"ab\x1b[?2026hX", at(3000), &mut EventBatch::new()));
    assert!(
        snapshot(
            lock(&state),
            t,
            (&mut full, &mut seen, false, &[], None, &[]),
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
            (&mut consumer_full, &mut consumer_seen, true, &[], None, &[]),
            3,
            at(4500),
            &mut s
        )
        .is_some()
    );
    let u = snapshot(
        lock(&state),
        t,
        (&mut full, &mut seen, false, &[], None, &[]),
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
            (&mut full, &mut seen, false, &[], None, &[]),
            5,
            at(4500),
            &mut s
        )
        .is_none(),
        "no further release: the new update keeps the frame"
    );
}

#[test]
fn terminal_colors_reach_existing_and_new_views_independently() {
    let first = SharedTerm::new(TermState::new(10, 3, 0));
    let second = SharedTerm::new(TermState::new(10, 3, 0));
    let mut s = scratch();
    let mut v = visible(&first);
    feed(&first, b"existing");
    let before = only(push_view(&mut v, &mut s, 1, &mut record));
    assert_eq!(before.colors, Some(Box::default()));
    feed(&first, b"\x1b]4;2;#abc123\x07\x1b]11;#112233\x07");
    let changed = only(push_view(&mut v, &mut s, 2, &mut record));
    assert!(changed.full);
    let colors = changed.colors.as_ref().expect("active palette");
    assert_eq!(colors.background, Some([17, 34, 51]));
    assert_eq!(colors.indexed.as_slice(), &[(2, [0xab, 0xc1, 0x23])]);
    feed(&second, b"\x1b]11;#abcdef\x07");
    let other = only(push_view(&mut visible(&second), &mut s, 3, &mut record));
    assert_eq!(
        other.colors.expect("second terminal").background,
        Some([0xab, 0xcd, 0xef])
    );
    let reshown = only(push_view(&mut visible(&first), &mut s, 4, &mut record));
    assert_eq!(reshown.colors, changed.colors);
    feed(&first, b"!");
    let delta = only(push_view(&mut v, &mut s, 5, &mut record));
    assert!(!delta.full);
    assert_eq!(delta.colors, None);
    feed(&first, b"\x1b]104\x07\x1b]111\x07");
    let reset = only(push_view(&mut v, &mut s, 6, &mut record));
    assert!(reset.full);
    assert_eq!(reset.colors, Some(Box::default()));
}

#[test]
fn scrolling_keeps_the_last_sent_colors_and_a_failed_send_retries() {
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    let (mut v, mut s) = (visible(&state), scratch());
    feed(&state, b"\x1b]4;8;#aabbcc\x07");
    let initial = only(push_view(&mut v, &mut s, 1, &mut record));
    assert!(initial.colors.is_some());
    v.primary = false; // A secondary view receives every row on every push.
    feed(&state, b"a\r\nb\r\nc\r\nd");
    let scroll = only(push_view(&mut v, &mut s, 2, &mut record));
    assert!(scroll.full);
    assert_eq!(scroll.colors, None);
    v.primary = true;
    feed(&state, b"\x1b]4;8;#112233\x07");
    let dropped = push_view(&mut v, &mut s, 3, &mut |_, _| {
        Err(io::ErrorKind::InvalidData.into())
    });
    assert_eq!(dropped, Vec::new());
    let retry = only(push_view(&mut v, &mut s, 4, &mut record));
    assert_eq!(
        retry.colors.expect("retried").indexed.as_slice(),
        &[(8, [17, 34, 51])]
    );
}
