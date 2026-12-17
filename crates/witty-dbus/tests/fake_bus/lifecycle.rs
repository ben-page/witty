//! Frames the reader skips or cannot read, and the end of the connection.

use super::*;

/// A frame of type 9: the Hello call with its type byte changed.
fn unknown_type_frame() -> Vec<u8> {
    let mut m = Message::method_call("/org/freedesktop/DBus", "Hello");
    m.serial = 7;
    let mut bytes = m.encode().unwrap();
    bytes[1] = 9;
    bytes
}

/// A signal frame whose body is `ay` of `n` bytes.
fn big_signal(n: usize) -> Vec<u8> {
    let mut m = Message::signal("/big", "org.example.I", "Big");
    m.serial = 8;
    m.signature = sig("ay");
    m.body = vec![Value::Bytes(Vec::new())];
    let mut bytes = m.encode().unwrap();
    // Patch the array length and the body length, then append the bytes: the encoder caps arrays itself.
    let body_len = 4 + n;
    let array_at = bytes.len() - 4;
    bytes[array_at..].copy_from_slice(&u32::try_from(n).unwrap().to_le_bytes());
    bytes[4..8].copy_from_slice(&u32::try_from(body_len).unwrap().to_le_bytes());
    bytes.resize(bytes.len() + n, 0xAB);
    bytes
}

#[test]
fn unknown_and_oversized_frames_are_skipped() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    let c = bus.connect();
    let rx = c.signals(MatchRule::new().member("After")).unwrap();

    bus.send_raw(c.unique_name(), &unknown_type_frame());
    // Over MAX_MESSAGE: discarded without being allocated, and the stream stays in step.
    bus.send_raw(c.unique_name(), &big_signal(witty_dbus::MAX_MESSAGE + 4096));
    // A frame of legal size that does not decode (an invalid boolean) is skipped too.
    let mut bad = Message::signal("/a", "org.example.I", "After");
    bad.serial = 9;
    bad.signature = sig("b");
    bad.body = vec![Value::Bool(true)];
    let mut bad = bad.encode().unwrap();
    let last = bad.len() - 4;
    bad[last] = 2;
    bus.send_raw(c.unique_name(), &bad);

    peer.emit(
        "/a",
        "org.example.I",
        "After",
        "s",
        vec![Value::Str("ok".into())],
    )
    .unwrap();
    let m = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(first_str(&m), "ok");
    assert!(witty_dbus::name_has_owner(&c, "org.example.Svc").unwrap());
}

#[test]
fn a_frame_that_cannot_be_resynchronised_ends_the_connection() {
    let bus = FakeBus::new();
    let c = bus.connect();
    let rx = c.signals(MatchRule::new().member("Never")).unwrap();
    // An unknown byte order: nothing after it can be trusted to start a frame.
    let mut garbage = unknown_type_frame();
    garbage[0] = b'x';
    bus.send_raw(c.unique_name(), &garbage);
    assert!(
        matches!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected)),
        "the signal channel closed"
    );
    assert!(matches!(
        witty_dbus::name_has_owner(&c, "org.example.Svc"),
        Err(DbusError::Disconnected)
    ));
}

#[test]
fn bus_going_away_fails_pending_calls() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    let (handler, calls) = recording_echo();
    peer.handle("/svc", handler);
    let c = bus.connect();
    let rx = c.signals(MatchRule::new().member("Never")).unwrap();

    let pending = {
        let c = c.clone();
        thread::spawn(move || {
            c.call(
                call_to("org.example.Svc", "/svc", "org.example.I", "Hold"),
                WAIT * 4,
            )
        })
    };
    calls.recv_timeout(WAIT).unwrap();
    let started = Instant::now();
    drop(bus);
    let err = pending.join().unwrap().unwrap_err();
    assert!(matches!(err, DbusError::Disconnected), "{err:?}");
    assert!(started.elapsed() < WAIT, "failed at once, not by timeout");
    // The signal channel closes, and later calls fail without waiting.
    assert!(matches!(
        rx.recv_timeout(WAIT),
        Err(RecvTimeoutError::Disconnected)
    ));
    assert!(matches!(
        c.call(
            call_to("org.example.Svc", "/svc", "org.example.I", "Echo"),
            WAIT
        ),
        Err(DbusError::Disconnected)
    ));
    assert!(matches!(
        c.emit("/a", "org.example.I", "M", "", vec![]),
        Err(DbusError::Disconnected)
    ));
}

#[test]
fn closed_reports_the_end_of_the_connection() {
    let ended = |rx: &Receiver<()>| {
        assert!(
            matches!(rx.recv_timeout(WAIT), Err(RecvTimeoutError::Disconnected)),
            "closed never receives, it disconnects"
        );
    };
    // The bus goes away.
    let bus = FakeBus::new();
    let c = bus.connect();
    let rx = c.closed();
    assert!(
        matches!(
            rx.recv_timeout(Duration::from_millis(50)),
            Err(RecvTimeoutError::Timeout)
        ),
        "open while the bus is there"
    );
    drop(bus);
    ended(&rx);
    // A receiver taken after the end is already disconnected.
    ended(&c.closed());
    // An explicit close.
    let bus = FakeBus::new();
    let c = bus.connect();
    let rx = c.closed();
    c.close();
    ended(&rx);
    // A frame that cannot be resynchronised.
    let c = bus.connect();
    let rx = c.closed();
    let mut garbage = unknown_type_frame();
    garbage[0] = b'x';
    bus.send_raw(c.unique_name(), &garbage);
    ended(&rx);
}

#[test]
fn dropping_every_clone_closes_the_connection() {
    let bus = FakeBus::new();
    let watcher = bus.connect();
    // Watch a name `c` claims after the subscription, so nothing from before it can arrive.
    let changes = name_owner_changes(&watcher, "org.example.Mine").unwrap();
    let c = bus.connect();
    let name = c.unique_name().to_owned();
    witty_dbus::request_name(&c, "org.example.Mine").unwrap();
    assert_eq!(
        changes.recv_timeout(WAIT).unwrap(),
        (None, Some(name.clone()))
    );
    let clone = c.clone();
    drop(c);
    drop(clone);
    assert_eq!(changes.recv_timeout(WAIT).unwrap(), (Some(name), None));
}

#[test]
fn a_connection_debug_names_it() {
    let bus = FakeBus::new();
    let c: Connection = bus.connect();
    assert!(format!("{c:?}").contains(c.unique_name()));
}
