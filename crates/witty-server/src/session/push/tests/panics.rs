use super::*;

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
                .push_cell('x', &[], witty_protocol::Style::default());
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
