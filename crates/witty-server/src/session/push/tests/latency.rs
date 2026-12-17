use super::*;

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
    latency.key(t, witty_platform::monotonic_ns());
    session.push(Duration::ZERO).expect("push");
    let got = FrameReader::new(&peer).read_msg::<ServerMsg>();
    assert!(
        matches!(got, Ok(Some(ServerMsg::TermUpdate(ref u))) if u.seq == 1),
        "{got:?}"
    );
    assert_eq!(latency.answer(t, u64::MAX), None, "the push answered it");
}
