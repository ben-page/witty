use super::*;
use crate::client::{QueueBudget, outbox};
use crossbeam_channel::{bounded, unbounded};
use jetty_platform::{accept, connect_at, listen_at, set_read_timeout};
use jetty_protocol::FrameReader;
use jetty_term::EventBatch;

fn lock(state: &SharedTerm) -> TermGuard<'_> {
    state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free")
}

fn scratch() -> Scratch {
    Scratch::new()
}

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
                (&mut full, &mut seen, primary, &[]),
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
            (&mut full, &mut seen, primary, &[]),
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
            (&mut full, &mut seen, false, &[]),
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
        (&mut full, &mut seen, false, &[]),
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
                (&mut full, &mut seen, primary, &[]),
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
            (&mut full, &mut seen, primary, &[]),
            2,
            deadline,
            &mut s,
        )
        .unwrap_or_else(|| panic!("primary {primary}: the deadline sends the frame"));
        assert!(u.full && u.changed.len() == 3, "primary {primary}: {u:?}");
        assert!(!full);
    }
}

fn fake_update(rows: u16) -> TermUpdate {
    let mut u = TermUpdate::default();
    u.seq = 7;
    u.rows = rows;
    u.full = true;
    u.cursor.col = 2;
    u.changed = (0..rows)
        .map(|index| {
            let mut r = EncodedRow::default();
            r.index = index;
            r
        })
        .collect();
    u
}

/// Refuses updates of more than 3 rows; records the rest.
fn limited(sent: &mut Vec<TermUpdate>, m: &ServerMsg) -> io::Result<()> {
    let ServerMsg::TermUpdate(u) = m else {
        return Ok(());
    };
    if u.changed.len() > 3 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    sent.push(u.clone());
    Ok(())
}

#[test]
fn oversized_update_is_split_not_dropped() {
    let mut sent: Vec<TermUpdate> = Vec::new();
    let mut out = WriteOutcome::default();
    let rows = write_update(&mut sent, fake_update(10), &mut out, &mut limited).expect("split");
    assert!(!out.dropped);
    assert_eq!(usize::try_from(out.written).ok(), Some(sent.len()));
    assert_eq!(rows.len(), 10);
    assert!(sent.iter().all(|u| u.changed.len() <= 3));
    assert!(
        sent.iter()
            .all(|u| !u.full && u.seq == 7 && u.cursor.col == 2)
    );
    let mut idx: Vec<u16> = sent
        .iter()
        .flat_map(|u| u.changed.iter().map(|r| r.index))
        .collect();
    idx.sort_unstable();
    assert_eq!(idx, (0..10).collect::<Vec<_>>());
}

#[test]
fn unframeable_single_row_is_dropped_and_nothing_counts_as_written() {
    let mut sent: Vec<TermUpdate> = Vec::new();
    let mut out = WriteOutcome::default();
    let rows = write_update(&mut sent, fake_update(1), &mut out, &mut |_, _| {
        Err(io::ErrorKind::InvalidData.into())
    })
    .expect("drop is not an error");
    assert!(out.dropped);
    assert_eq!(out.written, 0);
    assert!(rows.is_empty() && sent.is_empty());
}

#[test]
fn oversized_selected_text_is_answered_with_an_empty_one() {
    let mut sent: Vec<String> = Vec::new();
    let big = ServerMsg::SelectedText {
        text: jetty_protocol::WireText::cut("x".repeat(10)),
    };
    write_or_drop_with(&big, &mut |m| {
        let ServerMsg::SelectedText { text } = m else {
            return Ok(());
        };
        if text.len() > 3 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        sent.push(text.to_string());
        Ok(())
    })
    .expect("dropped, not an error");
    assert_eq!(sent, vec![String::new()]);
}

/// A terminal as `show` adds it, its damage consumed by this session:
/// its first update full.
fn visible(state: &SharedTerm) -> Visible {
    Visible {
        id: TerminalId::from(1),
        state: state.clone(),
        needs_full: true,
        primary: true,
        seen_releases: None,
        sent_starts: Vec::new(),
    }
}

/// One push of `v`, as `push_terminal` and `write_pushed` take it, its
/// frames handed to `write`: the updates written, in order.
fn push_view(
    v: &mut Visible,
    s: &mut Scratch,
    seq: u64,
    write: &mut dyn FnMut(&mut Vec<TermUpdate>, &ServerMsg) -> io::Result<()>,
) -> Vec<TermUpdate> {
    let state = v.state.clone();
    let snapped = snapshot(
        lock(&state),
        v.id,
        (
            &mut v.needs_full,
            &mut v.seen_releases,
            v.primary,
            &v.sent_starts,
        ),
        seq,
        Instant::now(),
        s,
    );
    let Some(update) = snapped else {
        return Vec::new();
    };
    let mut sent = Vec::new();
    let mut out = WriteOutcome::default();
    s.encoded = write_update(&mut sent, update, &mut out, write).expect("no write error");
    v.written(&mut out, &mut s.row_starts);
    sent
}

/// Writes every update.
#[expect(
    clippy::unnecessary_wraps,
    reason = "a writer for `write_update`, which may fail"
)]
fn record(sent: &mut Vec<TermUpdate>, m: &ServerMsg) -> io::Result<()> {
    if let ServerMsg::TermUpdate(u) = m {
        sent.push(u.clone());
    }
    Ok(())
}

fn feed(state: &SharedTerm, bytes: &[u8]) {
    state.with(|s| s.feed(bytes, Instant::now(), &mut EventBatch::new()));
}

/// The one update a push wrote.
fn only(mut sent: Vec<TermUpdate>) -> TermUpdate {
    assert_eq!(sent.len(), 1, "{sent:?}");
    sent.remove(0)
}

#[test]
fn unchanged_row_starts_are_not_sent() {
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    let (mut v, mut s) = (visible(&state), scratch());
    let first = only(push_view(&mut v, &mut s, 1, &mut record));
    assert!(first.full);
    assert_eq!(first.row_starts.as_ref().map(Vec::len), Some(3));
    // An edit in place: the rows still start where they did.
    feed(&state, b"hi");
    let second = only(push_view(&mut v, &mut s, 2, &mut record));
    assert!(!second.full, "{second:?}");
    assert_eq!(second.row_starts, None);
}

#[test]
fn a_scroll_sends_row_starts() {
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    let (mut v, mut s) = (visible(&state), scratch());
    let first = only(push_view(&mut v, &mut s, 1, &mut record)).row_starts;
    // Down to the bottom row: nothing moved yet.
    feed(&state, b"a\r\nb\r\nc");
    let moved = only(push_view(&mut v, &mut s, 2, &mut record));
    assert_eq!(moved.row_starts, None, "{moved:?}");
    // A newline at the bottom scrolls: every row starts a line later.
    feed(&state, b"\r\nd");
    let scrolled = only(push_view(&mut v, &mut s, 3, &mut record)).row_starts;
    assert!(scrolled.is_some() && scrolled != first, "{scrolled:?}");
    // And the next edit in place is back to none.
    feed(&state, b"e");
    let edited = only(push_view(&mut v, &mut s, 4, &mut record));
    assert_eq!(edited.row_starts, None, "{edited:?}");
}

#[test]
fn a_wrap_sends_row_starts() {
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    let (mut v, mut s) = (visible(&state), scratch());
    let first = only(push_view(&mut v, &mut s, 1, &mut record)).row_starts;
    // Past the first row's end: the second row now continues the first line.
    feed(&state, b"0123456789ab");
    let wrapped = only(push_view(&mut v, &mut s, 2, &mut record));
    assert!(
        wrapped.row_starts.is_some() && wrapped.row_starts != first,
        "{wrapped:?}"
    );
}

#[test]
fn a_full_update_always_carries_row_starts() {
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    let (mut v, mut s) = (visible(&state), scratch());
    let first = only(push_view(&mut v, &mut s, 1, &mut record)).row_starts;
    // A new view of the terminal: its first update is full, starts and all,
    // though they did not change.
    v.needs_full = true;
    let new_view = only(push_view(&mut v, &mut s, 2, &mut record));
    assert!(new_view.full);
    assert_eq!(new_view.row_starts, first);
    // A session that does not consume the damage sends every row, and the
    // starts with them, each time.
    v.primary = false;
    for seq in 3..5 {
        feed(&state, b"x");
        let u = only(push_view(&mut v, &mut s, seq, &mut record));
        assert!(u.full);
        assert_eq!(u.row_starts, first);
    }
    // A dropped frame: the starts it carried never reached the client, so
    // they are not the last sent, and the full update after it carries them.
    v.primary = true;
    feed(&state, b"\r\n\r\n\r\n");
    let dropped = push_view(&mut v, &mut s, 5, &mut |_, _| {
        Err(io::ErrorKind::InvalidData.into())
    });
    assert_eq!(dropped, Vec::new());
    assert!(v.needs_full);
    assert_eq!(Some(&v.sent_starts), first.as_ref(), "not advanced");
    let resync = only(push_view(&mut v, &mut s, 6, &mut record));
    assert!(resync.full);
    assert!(
        resync.row_starts.is_some() && resync.row_starts != first,
        "{resync:?}"
    );
}

#[test]
fn both_halves_of_a_split_update_agree_on_row_starts() {
    for starts in [
        Some(
            (0..10)
                .map(|line| Pos::new(jetty_protocol::ScreenView::Primary, line, 0))
                .collect::<Vec<_>>(),
        ),
        None,
    ] {
        let mut u = fake_update(10);
        u.full = false;
        u.row_starts.clone_from(&starts);
        let mut sent: Vec<TermUpdate> = Vec::new();
        let mut out = WriteOutcome::default();
        write_update(&mut sent, u, &mut out, &mut limited).expect("split");
        assert!(sent.len() > 1, "split");
        assert!(sent.iter().all(|u| u.row_starts == starts), "{sent:?}");
        assert_eq!(out.row_starts, starts, "handed back for reuse");
    }
}

/// The session records the starts it wrote: a second update of a terminal
/// whose rows start where they did carries none.
#[test]
fn a_session_sends_row_starts_only_when_they_changed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let peer = connect_at(&path).expect("connect");
    set_read_timeout(&peer, Some(Duration::from_secs(5))).expect("timeout");
    let stream = SharedStream::new(accept(&listener).expect("accept"));
    let (_out, inbox) = outbox(QueueBudget::default());
    let (_ctl_tx, ctl_rx) = bounded(1);
    let (wake_tx, wake_rx) = bounded(1);
    let damage = Arc::new(ClientDamage::new(wake_tx));
    let t = TerminalId::from(4);
    // This session consumes the terminal's damage, as its window's does.
    crate::damage::DamageMap::default().set_shown(&damage, &[], &[t], None);
    let mut session = Session::new(
        WindowId::from(1),
        stream,
        inbox,
        ctl_rx,
        wake_rx,
        Arc::clone(&damage),
        Instant::now(),
        Arc::new(KeyStamps::new(false)),
        unbounded().0,
    );
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    session.show(vec![Shown {
        id: t,
        state: state.clone(),
    }]);
    let mut reader = FrameReader::new(&peer);
    let mut next_update = || match reader.read_msg::<ServerMsg>() {
        Ok(Some(ServerMsg::TermUpdate(u))) => u,
        other => panic!("expected a TermUpdate, got {other:?}"),
    };
    session.push(Duration::ZERO).expect("push");
    let first = next_update();
    assert!(first.full && first.row_starts.is_some(), "{first:?}");
    feed(&state, b"hi");
    damage.mark(t);
    session.collect_damage();
    session.push(Duration::from_millis(1)).expect("push");
    let second = next_update();
    assert!(!second.full, "{second:?}");
    assert_eq!(second.row_starts, None);
}

#[test]
fn other_write_errors_end_the_push() {
    let mut sent: Vec<TermUpdate> = Vec::new();
    let mut out = WriteOutcome::default();
    let e = write_update(&mut sent, fake_update(2), &mut out, &mut |_, _| {
        Err(io::ErrorKind::BrokenPipe.into())
    })
    .expect_err("error");
    assert_eq!(e.kind(), io::ErrorKind::BrokenPipe);
}

#[test]
fn queued_messages_are_written_while_waiting_for_a_terminal_lock() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let peer = connect_at(&path).expect("connect");
    set_read_timeout(&peer, Some(Duration::from_secs(5))).expect("timeout");
    let mut stream = SharedStream::new(accept(&listener).expect("accept"));

    let state = SharedTerm::new(TermState::new(80, 24, 0));
    let (out_tx, inbox) = outbox(QueueBudget::default());
    assert!(out_tx.show(Vec::new()));
    assert!(out_tx.msg(ServerMsg::notice("hi")));
    let (locked_tx, locked_rx) = bounded(0);
    let (release_tx, release_rx) = bounded::<()>(0);
    let mut deferred = Vec::new();
    let mut queries = Queries::new();

    std::thread::scope(|s| {
        // Stands in for a PTY reader holding the lock through a long batch.
        s.spawn(|| {
            let _guard = lock(&state);
            locked_tx.send(()).expect("signal locked");
            release_rx.recv().expect("wait for release");
        });
        locked_rx.recv().expect("lock taken");
        let waiter = s.spawn(|| {
            lock_responsive(
                &state,
                &mut stream,
                &inbox,
                &mut deferred,
                &mut queries,
                None,
            )
            .is_ok_and(|g| g.is_some())
        });
        // The Notice must arrive while the lock is still held elsewhere.
        // Release before asserting so a regression fails, not hangs.
        let got = FrameReader::new(&peer).read_msg::<ServerMsg>();
        release_tx.send(()).expect("release");
        assert!(waiter.join().expect("waiter"));
        match got {
            Ok(Some(ServerMsg::Notice { text })) => assert_eq!(text, "hi"),
            other => panic!("expected the queued Notice while locked, got {other:?}"),
        }
    });
    assert_eq!(deferred.len(), 1, "Show is deferred, not applied mid-push");
    // Each item taken from the queue is uncounted, the deferred Show at its take.
    assert_eq!(inbox.latest.queued_msgs(), 0, "messages drift");
    assert_eq!(inbox.latest.queued_bytes(), 0, "bytes drift");
}

/// A `Show` the session takes as an event is uncounted, so a window that
/// changes what it shows many times is never over its budget for it.
#[test]
fn a_show_taken_as_an_event_is_uncounted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let _peer = connect_at(&path).expect("connect");
    let stream = SharedStream::new(accept(&listener).expect("accept"));
    let (out, inbox) = outbox(QueueBudget::default());
    let (_ctl_tx, ctl_rx) = bounded(1);
    let (wake_tx, wake_rx) = bounded(1);
    let mut session = Session::new(
        WindowId::from(1),
        stream,
        inbox,
        ctl_rx,
        wake_rx,
        Arc::new(ClientDamage::new(wake_tx)),
        Instant::now(),
        Arc::new(KeyStamps::new(false)),
        unbounded().0,
    );
    let t = TerminalId::from(4);
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    assert!(out.show(vec![Shown { id: t, state }]));
    assert_eq!(session.out.latest.queued_msgs(), 1, "counted while queued");
    let event = session.next_event(Some(Duration::ZERO));
    assert!(matches!(event, Event::Out(Ok(Outgoing::Show(_)))));
    assert!(session.handle(event).expect("handled"));
    assert!(session.visible.iter().any(|v| v.id == t), "shown");
    assert_eq!(session.out.latest.queued_msgs(), 0, "messages drift");
    assert_eq!(session.out.latest.queued_bytes(), 0, "bytes drift");
}

/// The latency trace: the update written after a key answers it, so the
/// key is no longer pending.
#[test]
fn a_written_update_answers_the_key_before_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let peer = connect_at(&path).expect("connect");
    set_read_timeout(&peer, Some(Duration::from_secs(5))).expect("timeout");
    let stream = SharedStream::new(accept(&listener).expect("accept"));
    let (_out, inbox) = outbox(QueueBudget::default());
    let (_ctl_tx, ctl_rx) = bounded(1);
    let (wake_tx, wake_rx) = bounded(1);
    let latency = Arc::new(KeyStamps::new(true));
    let mut session = Session::new(
        WindowId::from(1),
        stream,
        inbox,
        ctl_rx,
        wake_rx,
        Arc::new(ClientDamage::new(wake_tx)),
        Instant::now(),
        Arc::clone(&latency),
        unbounded().0,
    );
    let t = TerminalId::from(4);
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    session.show(vec![Shown { id: t, state }]);
    latency.key(t, jetty_platform::monotonic_ns());
    session.push(Duration::ZERO).expect("push");
    let got = FrameReader::new(&peer).read_msg::<ServerMsg>();
    assert!(
        matches!(got, Ok(Some(ServerMsg::TermUpdate(ref u))) if u.seq == 1),
        "{got:?}"
    );
    assert_eq!(latency.answer(t, u64::MAX), None, "the push answered it");
}

/// Standards §2: a panic in one terminal's snapshot ends that terminal,
/// not the session. The panicking terminal comes first in the push, and
/// it panics after the row buffers were taken, leaving junk in them as a
/// panic in the middle of encoding might.
#[test]
fn a_panicking_snapshot_skips_that_terminal_and_reports_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let peer = connect_at(&path).expect("connect");
    set_read_timeout(&peer, Some(Duration::from_secs(5))).expect("timeout");
    let stream = SharedStream::new(accept(&listener).expect("accept"));
    let (_out, inbox) = outbox(QueueBudget::default());
    let (_ctl_tx, ctl_rx) = bounded(1);
    let (wake_tx, wake_rx) = bounded(1);
    let (router_tx, router_rx) = unbounded();
    let damage = Arc::new(ClientDamage::new(wake_tx));
    let mut session = Session::new(
        WindowId::from(1),
        stream,
        inbox,
        ctl_rx,
        wake_rx,
        Arc::clone(&damage),
        Instant::now(),
        Arc::new(KeyStamps::new(false)),
        router_tx,
    );
    let (bad, good) = (TerminalId::from(1), TerminalId::from(2));
    let bad_state = SharedTerm::new(TermState::new(10, 3, 0));
    let good_state = SharedTerm::new(TermState::new(10, 3, 0));
    let shown = || {
        vec![
            Shown {
                id: bad,
                state: bad_state.clone(),
            },
            Shown {
                id: good,
                state: good_state.clone(),
            },
        ]
    };
    let reads = std::cell::Cell::new(0_u32);
    let mut snap = |g: TermGuard<'_>,
                    id: TerminalId,
                    full: (&mut bool, &mut Option<u64>, bool, &[Pos]),
                    seq: u64,
                    now: Instant,
                    s: &mut Scratch| {
        let u = snapshot(g, id, full, seq, now, s);
        if id == bad {
            reads.set(reads.get() + 1);
            s.rows.extend([7, 8, 9]);
            s.encoded.push(EncodedRow::default());
            s.row_starts.push(Pos::default());
            // A row half-built, as a panic in the middle of encoding
            // leaves it: it must not open the next terminal's first row.
            s.builder
                .push_cell('x', &[], jetty_protocol::Style::default());
            panic!("deliberate panic in snapshot");
        }
        u
    };
    let mut reader = FrameReader::new(&peer);
    let mut next_update = || match reader.read_msg::<ServerMsg>() {
        Ok(Some(ServerMsg::TermUpdate(u))) => u,
        other => panic!("expected a TermUpdate, got {other:?}"),
    };
    let indices = |u: &TermUpdate| u.changed.iter().map(|r| r.index).collect::<Vec<_>>();

    session.show(shown());
    session.push_with(Duration::ZERO, &mut snap).expect("push");
    let u = next_update();
    assert_eq!((u.term, u.seq, u.full), (good.into(), 1, true), "{u:?}");
    assert_eq!(indices(&u), vec![0, 1, 2], "every row, nothing left over");
    assert_eq!(u.row_starts.as_ref().map(Vec::len), Some(3));
    assert!(
        u.changed
            .iter()
            .all(|r| r.runs.iter().all(|run| !run.text.contains('x'))),
        "no half-built row from the panic: {u:?}"
    );
    assert_eq!(session.seq, 1, "the push counts once");
    assert!(
        matches!(router_rx.try_recv(), Ok(RouterMsg::TermPanicked(t, _)) if t == bad),
        "the terminal is reported"
    );

    // Before the router reacts, its view still shows the terminal, and
    // both terminals are damaged again.
    session.show(shown());
    good_state.with(|s| s.feed(b"hi", Instant::now(), &mut EventBatch::new()));
    damage.mark(bad);
    damage.mark(good);
    session.collect_damage();
    session
        .push_with(Duration::from_millis(1), &mut snap)
        .expect("push");
    let u = next_update();
    assert_eq!((u.term, u.seq), (good.into(), 2), "{u:?}");
    assert_eq!(
        indices(&u),
        vec![0, 1, 2],
        "the next push carries every row"
    );
    assert_eq!(reads.get(), 1, "the terminal is not read again");
    assert!(router_rx.try_recv().is_err(), "reported once");
}

/// A session on a connected socket that never carries a byte (the peer, the
/// folder and the outbox are dropped on return), with the router's inbox.
fn bare_session() -> (Session, crossbeam_channel::Receiver<RouterMsg>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let _peer = connect_at(&path).expect("connect");
    let stream = SharedStream::new(accept(&listener).expect("accept"));
    let (_out, inbox) = outbox(QueueBudget::default());
    let (_ctl_tx, ctl_rx) = bounded(1);
    let (wake_tx, wake_rx) = bounded(1);
    let (router_tx, router_rx) = unbounded();
    let session = Session::new(
        WindowId::from(1),
        stream,
        inbox,
        ctl_rx,
        wake_rx,
        Arc::new(ClientDamage::new(wake_tx)),
        Instant::now(),
        Arc::new(KeyStamps::new(false)),
        router_tx,
    );
    (session, router_rx)
}

/// The router drops a terminal's handle, then tells every session it
/// exited: the session forgets the id, so its list does not grow.
#[test]
fn a_session_forgets_a_panicked_terminal_when_it_exits() {
    let (mut session, router_rx) = bare_session();
    let (bad, other) = (TerminalId::from(1), TerminalId::from(2));
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    session.show(vec![Shown {
        id: bad,
        state: state.clone(),
    }]);
    session.stop_reading(bad, "snapshot", &"boom");
    assert_eq!(session.panicked, vec![bad]);
    assert!(router_rx.try_recv().is_ok(), "reported");

    // An exit for a terminal the session never saw changes nothing.
    session.forget(other);
    assert_eq!(session.panicked, vec![bad]);

    session.forget(bad);
    assert!(session.panicked.is_empty(), "the exit pruned the list");
}

/// The exit arrives before the panic report: the terminal is no longer
/// shown or pending, so no later push can read it and report it again.
#[test]
fn an_exit_before_the_panic_report_leaves_nothing_to_read() {
    let (mut session, router_rx) = bare_session();
    let t = TerminalId::from(1);
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    session.show(vec![Shown { id: t, state }]);
    session.forget(t);
    assert!(session.visible.is_empty() && session.pending.is_empty());
    session
        .push_with(Duration::ZERO, &mut |_: TermGuard<'_>,
                                         _: TerminalId,
                                         _: (
            &mut bool,
            &mut Option<u64>,
            bool,
            &[Pos],
        ),
                                         _: u64,
                                         _: Instant,
                                         _: &mut Scratch|
         -> Option<TermUpdate> {
            panic!("read a terminal that exited")
        })
        .expect("push");
    assert_eq!(session.panicked, Vec::<TerminalId>::new());
    assert!(router_rx.try_recv().is_err(), "nothing reported");
}

#[test]
fn pending_views_coalesce_to_the_latest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let peer = connect_at(&path).expect("connect");
    set_read_timeout(&peer, Some(Duration::from_secs(5))).expect("timeout");
    let stream = SharedStream::new(accept(&listener).expect("accept"));

    // A client that is not reading: the router keeps queueing.
    let (outbox, inbox) = outbox(QueueBudget::default());
    for i in 0..100u64 {
        let mut v = jetty_protocol::WorkspaceView::default();
        v.name = jetty_protocol::WireChars::cut(format!("v{i}"));
        outbox.msg(ServerMsg::Workspace(v));
        let mut sv = jetty_protocol::SessionView::default();
        sv.id = i.into();
        outbox.msg(ServerMsg::ClosedSessions([sv].into()));
    }
    outbox.msg(ServerMsg::notice("after"));
    assert_eq!(
        inbox.rx.len(),
        2,
        "one marker for the views, plus the notice"
    );
    outbox.close(ServerMsg::WindowClosed);

    let (_ctl_tx, ctl_rx) = bounded(1);
    let (wake_tx, wake_rx) = bounded(1);
    let session = Session::new(
        WindowId::from(1),
        stream,
        inbox,
        ctl_rx,
        wake_rx,
        Arc::new(ClientDamage::new(wake_tx)),
        Instant::now(),
        Arc::new(KeyStamps::new(false)),
        unbounded().0,
    );
    let runner = std::thread::spawn(move || session.run());
    let mut reader = FrameReader::new(&peer);
    let mut got = Vec::new();
    while let Ok(Some(m)) = reader.read_msg::<ServerMsg>() {
        got.push(m);
    }
    runner.join().expect("session");
    assert_eq!(got.len(), 4, "{got:?}");
    assert!(matches!(&got[0], ServerMsg::Workspace(v) if v.name == "v99"));
    assert!(matches!(&got[1], ServerMsg::ClosedSessions(l) if l[0].id.0 == 99));
    assert!(matches!(&got[2], ServerMsg::Notice { text } if text == "after"));
    assert!(matches!(got[3], ServerMsg::WindowClosed));
}
