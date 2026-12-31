use super::*;

/// A session owed a full update (newly shown, or an update was dropped)
/// still keeps the frame mid synchronized update, consumer or not, and
/// sends the full update once the update ends.
#[test]
fn a_full_update_waits_for_a_synchronized_update_to_end() {
    for primary in [true, false] {
        let state = SharedTerm::new(TermState::new(10, 3, 0));
        let t = TerminalId::from(1);
        let mut s = scratch();
        let now = Instant::now();
        state.with(|s| s.feed(b"ab\x1b[?2026hX", now, &mut EventBatch::new()));
        let (mut full, mut seen) = (true, None);
        assert!(
            snapshot(
                lock(&state),
                t,
                (&mut full, &mut seen, primary, &[], None, &[]),
                1,
                now,
                &mut s
            )
            .is_none(),
            "primary {primary}: held, nothing sent mid-update"
        );
        assert!(full, "primary {primary}: the full update is still owed");
        state.with(|s| s.feed(b"Y\x1b[?2026l", now, &mut EventBatch::new()));
        let u = snapshot(
            lock(&state),
            t,
            (&mut full, &mut seen, primary, &[], None, &[]),
            2,
            now,
            &mut s,
        )
        .expect("the update's end sends the frame");
        assert!(u.full && u.changed.len() == 3, "primary {primary}: {u:?}");
        assert!(!full);
    }
}

/// A session that has not snapshotted the terminal yet is owed no
/// released frame: newly shown mid synchronized update on a terminal
/// whose holds were released before, it sends nothing until the update
/// ends.
#[test]
fn a_newly_shown_session_waits_though_holds_were_released_before() {
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    let t = TerminalId::from(1);
    let mut s = scratch();
    let base = Instant::now();
    let now = base + Duration::from_millis(100);
    state.with(|s| {
        s.feed(b"\x1b[?2026h", base, &mut EventBatch::new());
        s.flush_sync();
        s.feed(b"ab\x1b[?2026hX", now, &mut EventBatch::new());
    });
    assert_eq!(state.with(|s| s.sync_releases()), 1);
    let (mut full, mut seen) = (true, None);
    assert!(
        snapshot(
            lock(&state),
            t,
            (&mut full, &mut seen, false, &[], None, &[]),
            1,
            now,
            &mut s
        )
        .is_none(),
        "held: nothing sent mid-update"
    );
    assert!(full, "the full update is still owed");
    state.with(|s| s.feed(b"Y\x1b[?2026l", now, &mut EventBatch::new()));
    let u = snapshot(
        lock(&state),
        t,
        (&mut full, &mut seen, false, &[], None, &[]),
        2,
        now,
        &mut s,
    )
    .expect("the update's end sends the frame");
    assert!(u.full && u.changed.len() == 3, "{u:?}");
    assert!(!full);
}

/// A full update a session owes waits for a synchronized update at most
/// until its deadline, consumer or not.
#[test]
fn a_full_update_is_sent_at_the_synchronized_update_deadline() {
    for primary in [true, false] {
        let state = SharedTerm::new(TermState::new(10, 3, 0));
        let t = TerminalId::from(1);
        let mut s = scratch();
        let now = Instant::now();
        state.with(|s| s.feed(b"ab\x1b[?2026hX", now, &mut EventBatch::new()));
        let deadline = state
            .with(|s| s.sync_deadline())
            .expect("a synchronized update is pending");
        let (mut full, mut seen) = (true, None);
        assert!(
            snapshot(
                lock(&state),
                t,
                (&mut full, &mut seen, primary, &[], None, &[]),
                1,
                now,
                &mut s
            )
            .is_none(),
            "primary {primary}: held before the deadline"
        );
        let u = snapshot(
            lock(&state),
            t,
            (&mut full, &mut seen, primary, &[], None, &[]),
            2,
            deadline,
            &mut s,
        )
        .unwrap_or_else(|| panic!("primary {primary}: the deadline sends the frame"));
        assert!(u.full && u.changed.len() == 3, "primary {primary}: {u:?}");
        assert!(!full);
    }
}
