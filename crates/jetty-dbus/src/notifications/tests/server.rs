//! The notification server: its presence, its capabilities and its owner changes.

use super::*;

#[test]
fn the_owner_at_start_is_known() {
    let bus = FakeBus::new();
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    assert_eq!(n.owner_at_start(), None, "no server yet");
    let (server, _calls) = fake_server(&bus);
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    assert_eq!(n.owner_at_start(), Some(unique(&server).as_str()));
}

#[test]
fn capabilities_are_read() {
    let bus = FakeBus::new();
    let (_server, _calls) = fake_server(&bus);
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    assert_eq!(
        n.capabilities().unwrap(),
        vec!["actions", "body", "body-markup"]
    );
}

#[test]
fn body_markup_is_read_from_the_capabilities() {
    let bus = FakeBus::new();
    let (_server, _calls) = fake_server(&bus);
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    assert!(n.body_markup().unwrap(), "a server listing body-markup");
    let bus = FakeBus::new();
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    let plain = bus.peer(NAME);
    plain.handle(PATH, |m: &Message| match m.member.as_deref() {
        Some("GetCapabilities") => {
            Reply::Ok(Signature::fixed("as"), vec![strings(&["actions", "body"])])
        }
        _ => Reply::unknown_method(m),
    });
    assert!(!n.body_markup().unwrap(), "a server without it");
}

#[test]
fn an_activatable_or_owned_notification_server_is_present() {
    let bus = FakeBus::new();
    let c = bus.connect();
    assert!(
        !notification_server_present(&c).unwrap(),
        "nothing on the bus"
    );
    bus.set_activatable(&["org.example.Other"]);
    assert!(
        !notification_server_present(&c).unwrap(),
        "another activatable name"
    );
    bus.set_activatable(&[NAME]);
    assert!(
        notification_server_present(&c).unwrap(),
        "activatable, not owned"
    );
    bus.set_activatable(&[]);
    let _server = bus.peer(NAME);
    assert!(
        notification_server_present(&c).unwrap(),
        "owned, not activatable"
    );
}

#[test]
fn no_server_is_an_error_not_a_hang() {
    let bus = FakeBus::new();
    let c = bus.connect();
    let n = Notifications::new(&c, &identity(), no_events()).unwrap();
    match n.notify(&note("s", "b", 1)) {
        Err(DbusError::Remote { name, .. }) => {
            assert_eq!(name, "org.freedesktop.DBus.Error.ServiceUnknown");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_new_server_owner_is_reported_before_its_signals() {
    let bus = FakeBus::new();
    let (first, _calls) = fake_server(&bus);
    let c = bus.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    let _n = Notifications::new(&c, &identity(), tx).unwrap();
    // The same owner asking for its name again changes nothing: the next events are the restart's.
    assert_eq!(
        request_name(first.connection(), NAME).unwrap(),
        RequestNameReply::AlreadyOwner
    );
    // The server leaves and none follows: its ids are gone all the same.
    first.connection().close();
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::ServerChanged { owner: None }
    );
    // A new server, and a click on its id 1 right after it took the name: the change, naming it, comes first.
    let (second, _calls) = fake_server(&bus);
    action(&second, 1, "default");
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::ServerChanged {
            owner: Some(unique(&second))
        }
    );
    assert_eq!(events.recv_timeout(WAIT).unwrap(), clicked(1, None));
}

#[test]
fn a_first_server_after_the_client_started_is_reported() {
    let bus = FakeBus::new();
    let c = bus.connect();
    let (tx, events) = unbounded::<NotificationEvent>();
    let _n = Notifications::new(&c, &identity(), tx).unwrap();
    let (server, _calls) = fake_server(&bus);
    closed(&server, 4);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::ServerChanged {
            owner: Some(unique(&server))
        }
    );
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::Closed { id: 4 }
    );
}

#[test]
fn a_flood_of_signals_never_costs_the_owner_change() {
    let bus = FakeBus::new();
    let (first, _calls) = fake_server(&bus);
    let c = bus.connect();
    // Nobody reads the events yet, so the worker stops at the first one and the queue behind it fills.
    let (tx, events) = bounded::<NotificationEvent>(0);
    let _n = Notifications::new(&c, &identity(), tx).unwrap();
    for id in 1..=u32::try_from(SIGNAL_QUEUE + 44).unwrap() {
        closed(&first, id);
    }
    let observer = bus.connect();
    let left = crate::name_owner_changes(&observer, NAME).unwrap();
    first.connection().close();
    while left.recv_timeout(WAIT).unwrap().1.is_some() {}
    let (second, _calls) = fake_server(&bus);
    // Everything of the old server first, then both changes (it left; another came), none lost.
    let mut owners = Vec::new();
    while owners.len() < 2 {
        if let NotificationEvent::ServerChanged { owner } = events.recv_timeout(WAIT).unwrap() {
            owners.push(owner);
        }
    }
    assert_eq!(owners, [None, Some(unique(&second))]);
    closed(&second, 9999);
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        NotificationEvent::Closed { id: 9999 }
    );
}
