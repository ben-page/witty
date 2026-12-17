//! The events a notification raises: clicks with their token, closes, and the signals ignored.

use super::*;

#[test]
fn click_carries_the_token() {
    let bus = FakeBus::new();
    let (server, _calls) = fake_server(&bus);
    let c = bus.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    let _n = Notifications::new(&c, &identity(), tx).unwrap();
    token(&server, 1, "tok-1");
    action(&server, 1, "default");
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        clicked(1, Some("tok-1"))
    );
    // The action reported by its label is a click too.
    token(&server, 2, "tok-2");
    action(&server, 2, "Open");
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        clicked(2, Some("tok-2"))
    );
}

#[test]
fn click_without_token() {
    let bus = FakeBus::new();
    let (server, _calls) = fake_server(&bus);
    let c = bus.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    let _n = Notifications::new(&c, &identity(), tx).unwrap();
    // No token ever comes: after the grace the click goes on without one.
    action(&server, 3, "default");
    assert_eq!(events.recv_timeout(WAIT).unwrap(), clicked(3, None));
}

#[test]
fn a_token_just_after_the_click_still_attaches() {
    let bus = FakeBus::new();
    let (server, _calls) = fake_server(&bus);
    let c = bus.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    // The clock stands still, so the token is inside the grace however slowly the test runs.
    let clock = ManualClock::new();
    let _n = Notifications::with_clock(&c, &identity(), tx, clock.clock()).unwrap();
    action(&server, 4, "some-other-action");
    action(&server, 4, "default");
    token(&server, 4, "late");
    assert_eq!(events.recv_timeout(WAIT).unwrap(), clicked(4, Some("late")));
}

#[test]
fn closed_signal_is_reported() {
    let bus = FakeBus::new();
    let (server, _calls) = fake_server(&bus);
    let c = bus.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    let clock = ManualClock::new();
    let _n = Notifications::with_clock(&c, &identity(), tx, clock.clock()).unwrap();
    closed(&server, 1);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::Closed { id: 1 }
    );
    // A click still waiting for its token goes first, without one: the server is done with that notification.
    action(&server, 5, "default");
    closed(&server, 5);
    assert_eq!(events.recv_timeout(WAIT).unwrap(), clicked(5, None));
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::Closed { id: 5 }
    );
}

#[test]
fn signals_from_another_connection_are_ignored() {
    let bus = FakeBus::new();
    let (server, _calls) = fake_server(&bus);
    let rogue = bus.connect();
    let c = bus.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    let _n = Notifications::new(&c, &identity(), tx).unwrap();
    for (member, body) in [
        (
            "ActivationToken",
            vec![Value::U32(1), Value::Str("forged".into())],
        ),
        (
            "ActionInvoked",
            vec![Value::U32(1), Value::Str("default".into())],
        ),
    ] {
        let mut m = Message::signal(PATH, NAME, member);
        m.signature = Signature::fixed("us");
        m.body = body;
        rogue.send(m).unwrap();
    }
    // The rogue's signals were sent first; the next event is the server's.
    closed(&server, 9);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::Closed { id: 9 }
    );
}

#[test]
fn malformed_signals_are_ignored() {
    let bus = FakeBus::new();
    let (server, _calls) = fake_server(&bus);
    let c = bus.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    let _n = Notifications::new(&c, &identity(), tx).unwrap();
    emit(&server, "ActionInvoked", "s", vec![Value::Str("1".into())]);
    emit(&server, "NotificationClosed", "u", vec![Value::U32(1)]);
    closed(&server, 2);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::Closed { id: 2 }
    );
}

#[test]
fn dropping_notifications_stops_its_events() {
    let bus = FakeBus::new();
    let (_server, _calls) = fake_server(&bus);
    let c = bus.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    let n = Notifications::new(&c, &identity(), tx).unwrap();
    drop(n);
    assert_eq!(
        events.recv_timeout(WAIT),
        Err(RecvTimeoutError::Disconnected)
    );
}
