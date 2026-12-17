use super::*;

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
                .map(|line| Pos::new(witty_protocol::ScreenView::Primary, line, 0))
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
