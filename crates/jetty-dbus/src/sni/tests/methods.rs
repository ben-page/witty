//! The item's methods: activation and the calls that do nothing.

use super::*;

#[test]
fn activate_with_provided_token() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let (tx, events) = unbounded::<TrayEvent>();
    let clock = ManualClock::new();
    let _item =
        StatusNotifier::start_with_clock(&c, &identity(), model(), tx, clock.clock()).unwrap();
    provide_token(&host, "tok-1");
    activate(&host);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        TrayEvent::Activated {
            token: Some("tok-1".into())
        }
    );
    // Used once; a host that sends no token gets an event without one, at once.
    activate(&host);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        TrayEvent::Activated { token: None }
    );
    // A token older than 100 ms is not used.
    provide_token(&host, "stale");
    clock.advance(Duration::from_millis(101));
    activate(&host);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        TrayEvent::Activated { token: None }
    );
    // A menu click takes a token the same way.
    provide_token(&host, "tok-2");
    event(&host, 2).unwrap();
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        TrayEvent::Menu {
            id: 2,
            token: Some("tok-2".into())
        }
    );
    event(&host, 2).unwrap();
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        TrayEvent::Menu { id: 2, token: None }
    );
    // An invalid token is dropped.
    provide_token(&host, "has space");
    activate(&host);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        TrayEvent::Activated { token: None }
    );
}

#[test]
fn other_item_methods_are_no_ops() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let (tx, events) = unbounded::<TrayEvent>();
    let _item = StatusNotifier::start(&c, &identity(), model(), tx).unwrap();
    for (member, sig, body) in [
        (
            "SecondaryActivate",
            "ii",
            vec![Value::I32(1), Value::I32(2)],
        ),
        ("ContextMenu", "ii", vec![Value::I32(1), Value::I32(2)]),
        (
            "Scroll",
            "is",
            vec![Value::I32(1), Value::Str("vertical".into())],
        ),
    ] {
        assert!(
            item_call(&host, member, sig, body).body.is_empty(),
            "{member}"
        );
    }
    activate(&host);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        TrayEvent::Activated { token: None }
    );
    assert!(events.try_recv().is_err(), "only Activate made an event");
    match call(&host, ITEM_PATH, ITEM_INTERFACE, "Nope", "", vec![]) {
        Err(DbusError::Remote { name, .. }) => assert_eq!(name, error_name::UNKNOWN_METHOD),
        other => panic!("{other:?}"),
    }
    match call(
        &host,
        ITEM_PATH,
        ITEM_INTERFACE,
        "ProvideXdgActivationToken",
        "u",
        vec![Value::U32(1)],
    ) {
        Err(DbusError::Remote { name, .. }) => assert_eq!(name, error_name::INVALID_ARGS),
        other => panic!("{other:?}"),
    }
}
