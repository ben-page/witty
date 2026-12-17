//! Calls: replies matched to their serial, timeouts, errors and a connection that refuses or loses them.

use super::*;

#[test]
fn hello_gives_a_unique_name() {
    let bus = FakeBus::new();
    let a = bus.connect();
    let b = bus.connect();
    assert!(a.unique_name().starts_with(":1."), "{}", a.unique_name());
    assert_ne!(a.unique_name(), b.unique_name());
    let hellos: Vec<_> = bus
        .log()
        .into_iter()
        .filter(|m| m.member.as_deref() == Some("Hello"))
        .map(|m| m.sender)
        .collect();
    assert_eq!(
        hellos,
        vec![
            Some(a.unique_name().to_owned()),
            Some(b.unique_name().to_owned())
        ]
    );
}

#[test]
fn call_matches_reply_by_serial_out_of_order() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    let (handler, calls) = recording_echo();
    peer.handle("/svc", handler);
    let c = bus.connect();

    // A first call the peer holds unanswered...
    let first = {
        let c = c.clone();
        thread::spawn(move || {
            let m = with_str(
                call_to("org.example.Svc", "/svc", "org.example.I", "Hold"),
                "A",
            );
            c.call(m, WAIT)
        })
    };
    let held = calls.recv_timeout(WAIT).unwrap();
    assert_eq!(held.member.as_deref(), Some("Hold"));

    // ...then a second call that is answered first.
    let m = with_str(
        call_to("org.example.Svc", "/svc", "org.example.I", "Echo"),
        "B",
    );
    let reply = c.call(m, WAIT).unwrap();
    assert_eq!(first_str(&reply), "B");
    assert_eq!(reply.kind, MessageType::MethodReturn);

    // Now the first call's reply, matched by its serial.
    let mut late = Message::method_return(held.serial);
    late.destination = held.sender.clone();
    late.signature = sig("s");
    late.body = vec![Value::Str("A-reply".into())];
    peer.connection().send(late).unwrap();
    let reply = first.join().unwrap().unwrap();
    assert_eq!(first_str(&reply), "A-reply");
}

#[test]
fn call_times_out_and_late_reply_is_dropped() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    let (handler, calls) = recording_echo();
    peer.handle("/svc", handler);
    let c = bus.connect();
    let sync = c.signals(MatchRule::new().member("Sync")).unwrap();

    let timeout = Duration::from_millis(100);
    let started = Instant::now();
    let err = c
        .call(
            call_to("org.example.Svc", "/svc", "org.example.I", "Hold"),
            timeout,
        )
        .unwrap_err();
    assert!(matches!(err, DbusError::Timeout(_)), "{err:?}");
    assert!(started.elapsed() >= timeout);

    // The reply arrives after the caller gave up: nobody waits for it, and it does not answer the next call.
    let held = calls.recv_timeout(WAIT).unwrap();
    let mut late = Message::method_return(held.serial);
    late.destination = held.sender.clone();
    late.signature = sig("s");
    late.body = vec![Value::Str("late".into())];
    peer.connection().send(late).unwrap();
    // Signals from one sender arrive in order: with the Sync signal seen, `c` has routed (and dropped) the late reply.
    peer.emit("/svc", "org.example.I", "Sync", "", vec![])
        .unwrap();
    sync.recv_timeout(WAIT).unwrap();

    let m = with_str(
        call_to("org.example.Svc", "/svc", "org.example.I", "Echo"),
        "next",
    );
    assert_eq!(first_str(&c.call(m, WAIT).unwrap()), "next");
}

#[test]
fn error_reply_is_an_error_with_its_name() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    peer.handle("/svc", |_: &Message| {
        Reply::Error("org.example.Error.Nope".into(), "not today".into())
    });
    let c = bus.connect();
    let err = c
        .call(
            call_to("org.example.Svc", "/svc", "org.example.I", "Anything"),
            WAIT,
        )
        .unwrap_err();
    match err {
        DbusError::Remote { name, message } => {
            assert_eq!(name, "org.example.Error.Nope");
            assert_eq!(message, "not today");
        }
        other => panic!("expected a remote error, got {other:?}"),
    }
    // A destination nobody owns is the bus's error.
    let err = c
        .call(
            call_to("org.example.Nobody", "/x", "org.example.I", "M"),
            WAIT,
        )
        .unwrap_err();
    assert!(
        matches!(&err, DbusError::Remote { name, .. } if name == "org.freedesktop.DBus.Error.ServiceUnknown"),
        "{err:?}"
    );
}

#[test]
fn a_closed_connection_refuses_calls() {
    let bus = FakeBus::new();
    let c = bus.connect();
    c.close();
    assert!(matches!(
        witty_dbus::name_has_owner(&c, "org.example.Svc"),
        Err(DbusError::Disconnected)
    ));
}

#[test]
fn a_call_whose_recipient_leaves_unanswered_fails_with_no_reply() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    let (handler, calls) = recording_echo();
    peer.handle("/svc", handler);
    let c = bus.connect();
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
    // The recipient leaves without replying: the bus answers for it, as dbus-daemon does.
    let started = Instant::now();
    peer.connection().close();
    let err = pending.join().unwrap().unwrap_err();
    assert!(
        matches!(&err, DbusError::Remote { name, .. } if name == "org.freedesktop.DBus.Error.NoReply"),
        "{err:?}"
    );
    assert!(started.elapsed() < WAIT, "failed at once, not by timeout");
    // An answered call leaves nothing pending: the next one to a new owner works as usual.
    let next = bus.peer("org.example.Svc");
    let (handler, _calls) = recording_echo();
    next.handle("/svc", handler);
    let reply = c
        .call(
            with_str(
                call_to("org.example.Svc", "/svc", "org.example.I", "Echo"),
                "hi",
            ),
            WAIT,
        )
        .unwrap();
    assert_eq!(first_str(&reply), "hi");
}

#[test]
fn slow_handler_does_not_stall_replies() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    let (handler, _calls) = recording_echo();
    peer.handle("/svc", handler);
    let c = bus.connect();
    let (release, wait) = unbounded::<()>();
    let (entered, in_handler) = unbounded::<()>();
    c.export(
        "/slow",
        Box::new(move |_: &Message| {
            entered.send(()).unwrap();
            wait.recv_timeout(WAIT).ok();
            Reply::Ok(Signature::default(), vec![])
        }),
    )
    .unwrap();

    let slow = {
        let caller = peer.connection().clone();
        let dest = c.unique_name().to_owned();
        thread::spawn(move || caller.call(call_to(&dest, "/slow", "org.example.I", "Slow"), WAIT))
    };
    in_handler.recv_timeout(WAIT).unwrap();
    // The dispatch thread is busy; the reader still delivers this reply.
    let m = with_str(
        call_to("org.example.Svc", "/svc", "org.example.I", "Echo"),
        "fast",
    );
    assert_eq!(first_str(&c.call(m, WAIT).unwrap()), "fast");
    release.send(()).unwrap();
    slow.join().unwrap().unwrap();
}
