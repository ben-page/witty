//! Showing and closing notifications: the fields sent, the identity, the stack and the close calls.

use super::*;

#[test]
fn a_notification_that_never_expires_sends_timeout_zero() {
    let bus = FakeBus::new();
    let (_server, calls) = fake_server(&bus);
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), unbounded::<NotificationEvent>().0).unwrap();
    let mut never = note("s", "b", 1);
    never.expiry = Expiry::Never;
    n.notify(&never).unwrap();
    let m = calls.recv_timeout(WAIT).unwrap();
    assert_eq!(m.body.get(7), Some(&Value::I32(0)), "{:?}", m.body);
}

#[test]
fn notify_sends_the_fields_and_returns_the_id_and_the_server() {
    let bus = FakeBus::new();
    let (server, calls) = fake_server(&bus);
    let c = bus.connect();
    let (tx, _events) = unbounded::<NotificationEvent>();
    let n = Notifications::new(&c, &identity(), tx).unwrap();
    // The text goes as given: escaping is the caller's choice (it knows the server's capabilities).
    let shown = n.notify(&note("Build", "a <b> & c", 2)).unwrap();
    assert_eq!(
        shown,
        Shown {
            id: 1,
            server: unique(&server),
        },
        "the id, and the unique name of the server that answered"
    );
    let m = calls.recv_timeout(WAIT).unwrap();
    assert_eq!(m.member.as_deref(), Some("Notify"));
    assert_eq!(m.interface.as_deref(), Some(NAME));
    assert_eq!(m.signature.as_str(), "susssasa{sv}i");
    assert_eq!(
        m.body,
        vec![
            Value::Str("Example App".into()),
            Value::U32(0),
            Value::Str("org.example.app".into()),
            Value::Str("Build".into()),
            Value::Str("a <b> & c".into()),
            strings(&["default", "Open"]),
            Value::Dict(
                Signature::fixed("s"),
                Signature::fixed("v"),
                vec![
                    (
                        Value::Str("desktop-entry".into()),
                        Value::Variant(Box::new(Value::Str("org.example.App".into())))
                    ),
                    (
                        Value::Str("urgency".into()),
                        Value::Variant(Box::new(Value::Byte(2)))
                    ),
                ]
            ),
            Value::I32(-1),
        ]
    );
}

#[test]
fn the_identity_given_is_what_the_server_sees() {
    let bus = FakeBus::new();
    let (server, calls) = fake_server(&bus);
    let c = bus.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    let n = Notifications::new(&c, &identity(), tx).unwrap();
    n.notify(&note("s", "b", 1)).unwrap();
    let m = calls.recv_timeout(WAIT).unwrap();
    assert_eq!(m.body.first(), Some(&Value::Str("Example App".into())));
    assert_eq!(m.body.get(2), Some(&Value::Str("org.example.app".into())));
    assert_eq!(m.body.get(5), Some(&strings(&["default", "Open"])));
    let Some(Value::Dict(_, _, hints)) = m.body.get(6) else {
        panic!("{:?}", m.body)
    };
    assert!(hints.contains(&(
        Value::Str("desktop-entry".into()),
        Value::Variant(Box::new(Value::Str("org.example.App".into())))
    )));
    // A server that reports the label: the given label is a click; Witty's label means nothing here. Both go
    // through one queue in order, so the first event says which counted.
    action(&server, 1, "Show");
    action(&server, 2, "Open");
    assert_eq!(events.recv_timeout(WAIT).unwrap(), clicked(2, None));
    closed(&server, 3);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::Closed { id: 3 }
    );
}

#[test]
fn urgency_above_critical_is_sent_as_critical() {
    let bus = FakeBus::new();
    let (_server, calls) = fake_server(&bus);
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    n.notify(&note("s", "b", 9)).unwrap();
    let m = calls.recv_timeout(WAIT).unwrap();
    let Some(Value::Dict(_, _, hints)) = m.body.get(6) else {
        panic!("{:?}", m.body)
    };
    assert!(hints.contains(&(
        Value::Str("urgency".into()),
        Value::Variant(Box::new(Value::Byte(2)))
    )));
}

#[test]
fn notifications_stack() {
    let bus = FakeBus::new();
    let (_server, calls) = fake_server(&bus);
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    assert_eq!(n.notify(&note("one", "", 1)).unwrap().id, 1);
    assert_eq!(n.notify(&note("two", "", 1)).unwrap().id, 2);
    for _ in 0..2 {
        let m = calls.recv_timeout(WAIT).unwrap();
        assert_eq!(m.body.get(1), Some(&Value::U32(0)), "replaces_id is 0");
    }
}

#[test]
fn close_calls_close_notification() {
    let bus = FakeBus::new();
    let (server, calls) = fake_server(&bus);
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    n.close(5, &unique(&server)).unwrap();
    let m = calls.recv_timeout(WAIT).unwrap();
    assert_eq!(m.member.as_deref(), Some("CloseNotification"));
    assert_eq!(m.destination, Some(unique(&server)));
    assert_eq!(m.signature.as_str(), "u");
    assert_eq!(m.body, vec![Value::U32(5)]);
}

#[test]
fn a_notification_is_closed_at_the_server_that_showed_it() {
    let bus = FakeBus::new();
    let (first, first_calls) = fake_server(&bus);
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    let shown = n.notify(&note("s", "b", 1)).unwrap();
    first_calls.recv_timeout(WAIT).unwrap();
    // The first server gives the name up (it stays on the bus) and a second one takes it.
    release_name(first.connection(), NAME).unwrap();
    let (_second, second_calls) = fake_server(&bus);
    n.close(shown.id, &shown.server).unwrap();
    let m = first_calls.recv_timeout(WAIT).unwrap();
    assert_eq!(m.member.as_deref(), Some("CloseNotification"));
    assert_eq!(m.body, vec![Value::U32(shown.id)]);
    // The second server gets nothing for the first one's id: its first call is the next show.
    n.notify(&note("s", "b", 1)).unwrap();
    assert_eq!(
        second_calls.recv_timeout(WAIT).unwrap().member.as_deref(),
        Some("Notify")
    );
}

#[test]
fn a_close_needs_a_unique_name() {
    let bus = FakeBus::new();
    let (_server, calls) = fake_server(&bus);
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    // The well-known name reaches whoever owns it now, which may not be the server that gave the id.
    assert!(matches!(n.close(1, NAME), Err(DbusError::InvalidValue(_))));
    n.notify(&note("s", "b", 1)).unwrap();
    assert_eq!(
        calls.recv_timeout(WAIT).unwrap().member.as_deref(),
        Some("Notify"),
        "nothing was sent for the refused close"
    );
}
