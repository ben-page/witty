use super::*;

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
fn other_write_errors_end_the_push() {
    let mut sent: Vec<TermUpdate> = Vec::new();
    let mut out = WriteOutcome::default();
    let e = write_update(&mut sent, fake_update(2), &mut out, &mut |_, _| {
        Err(io::ErrorKind::BrokenPipe.into())
    })
    .expect_err("error");
    assert_eq!(e.kind(), io::ErrorKind::BrokenPipe);
}

/// Give terminal 1 one row that the real frame writer must refuse.
fn oversized_first(
    guard: TermGuard<'_>,
    id: TerminalId,
    full: SnapshotState<'_>,
    seq: u64,
    now: Instant,
    s: &mut Scratch,
) -> Option<TermUpdate> {
    let mut update = snapshot(guard, id, full, seq, now, s)?;
    if id == TerminalId::from(1) {
        update.changed[0].runs[0].text = "x".repeat(witty_protocol::MAX_SERVER_FRAME);
    }
    Some(update)
}

#[test]
fn a_push_that_wrote_nothing_is_not_counted() {
    use crate::client::Control;
    use crate::session::{Event, test_support::fixture};

    let mut f = fixture();
    let now = Duration::ZERO;
    let (bad, good) = (TerminalId::from(1), TerminalId::from(2));
    let state = SharedTerm::new(TermState::new(10, 1, 0));
    feed(&state, b"x");
    let first = || Shown {
        id: bad,
        state: state.clone(),
    };
    f.session.show(vec![first()]);
    f.session.push_with(now, &mut oversized_first).unwrap();
    f.hand_over_sync(1);
    assert_eq!(f.read(), ServerMsg::Synced { id: 1 });
    assert_eq!(f.session.seq, 0);
    assert!(f.session.visible[0].needs_full);

    f.session.damage.mark(bad);
    f.session.collect_damage();
    f.session.show(vec![
        first(),
        Shown {
            id: good,
            state: SharedTerm::new(TermState::new(10, 1, 0)),
        },
    ]);
    assert_eq!(f.session.pending, [bad, good]);
    assert_eq!(f.session.wait_time(now), Some(Duration::ZERO));
    f.session.push_with(now, &mut oversized_first).unwrap();
    let ServerMsg::TermUpdate(update) = f.read() else {
        panic!("expected the second terminal's update");
    };
    assert_eq!((update.term, update.seq), (good.into(), 1));
    assert_eq!(f.session.seq, 1);
    assert!(f.session.visible[0].needs_full);

    // Use the remaining credit, then acknowledge just the mixed push.
    let next = f.session.pacer.min_interval();
    f.session.damage.mark(bad);
    f.session.collect_damage();
    assert_eq!(f.session.wait_time(next), Some(Duration::ZERO));
    f.session.push(next).unwrap();
    assert!(
        matches!(f.read(), ServerMsg::TermUpdate(u) if u.term == bad.into() && u.full && u.seq == 2)
    );
    assert_eq!(f.session.pacer.ready_at(next), None);
    let done = Control::FrameDone {
        seq: update.seq,
        draw_ms: 1.0,
    };
    f.session.handle(Event::Ctl(Ok(done))).unwrap();
    assert!(f.session.pacer.ready_at(next).is_some());
}

#[test]
fn a_split_full_palette_reset_stays_explicit() {
    let mut u = fake_update(10);
    u.full = true;
    u.colors = Some(Box::default());
    let mut sent = Vec::new();
    write_update(&mut sent, u, &mut WriteOutcome::default(), &mut limited).expect("split");
    assert!(sent.len() > 1);
    assert!(
        sent.iter()
            .all(|u| !u.full
                && u.colors.as_deref() == Some(&witty_protocol::ScreenColors::default()))
    );
}
