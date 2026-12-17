//! Signals: match rules, name owner changes, full queues and the sender a rule names.

use super::*;

#[test]
fn signals_are_filtered_by_rule() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    let c = bus.connect();
    let rule = MatchRule::new()
        .path("/a")
        .interface("org.example.I")
        .member("Ping")
        .arg0("it's");
    let rx = c.signals(rule).unwrap();

    // The bus got the rule string, apostrophe escaped as the spec says.
    let add = bus
        .log()
        .into_iter()
        .find(|m| m.member.as_deref() == Some("AddMatch"))
        .unwrap();
    assert_eq!(
        first_str(&add),
        "type='signal',path='/a',interface='org.example.I',member='Ping',arg0='it'\\''s'"
    );

    let emit = |path: &str, interface: &str, member: &str, arg: &str| {
        peer.emit(path, interface, member, "s", vec![Value::Str(arg.into())])
            .unwrap();
    };
    emit("/a", "org.example.I", "Ping", "it's"); // matches
    emit("/b", "org.example.I", "Ping", "it's"); // other path
    emit("/a", "org.example.J", "Ping", "it's"); // other interface
    emit("/a", "org.example.I", "Pong", "it's"); // other member
    emit("/a", "org.example.I", "Ping", "other"); // other arg0
    emit("/a", "org.example.I", "Ping", "it's"); // matches

    // The fake bus broadcasts every signal, so only the local filter stands between them and the receiver.
    for _ in 0..2 {
        let m = rx.recv_timeout(WAIT).unwrap();
        assert_eq!(m.path.as_deref(), Some("/a"));
        assert_eq!(m.member.as_deref(), Some("Ping"));
        assert_eq!(m.sender.as_deref(), Some(peer.connection().unique_name()));
        assert_eq!(first_str(&m), "it's");
    }
    assert!(
        rx.try_recv().is_err(),
        "the second match was the last signal"
    );

    // A sender given as a unique name is filtered locally too.
    let other = bus.peer("org.example.Other");
    let from_peer = c
        .signals(
            MatchRule::new()
                .sender(peer.connection().unique_name())
                .member("Tick"),
        )
        .unwrap();
    other
        .emit(
            "/t",
            "org.example.I",
            "Tick",
            "s",
            vec![Value::Str("no".into())],
        )
        .unwrap();
    peer.emit(
        "/t",
        "org.example.I",
        "Tick",
        "s",
        vec![Value::Str("yes".into())],
    )
    .unwrap();
    assert_eq!(first_str(&from_peer.recv_timeout(WAIT).unwrap()), "yes");
}

#[test]
fn name_owner_changes_are_reported() {
    let bus = FakeBus::new();
    let c = bus.connect();
    let changes = name_owner_changes(&c, "org.example.Svc").unwrap();
    let peer = bus.peer("org.example.Svc");
    let owner = peer.connection().unique_name().to_owned();
    assert_eq!(
        changes.recv_timeout(WAIT).unwrap(),
        (None, Some(owner.clone()))
    );
    // Another name's changes are filtered out (arg0), and so is the peer's own unique name going away.
    let _other = bus.peer("org.example.Other");
    peer.connection().close();
    assert_eq!(changes.recv_timeout(WAIT).unwrap(), (Some(owner), None));
}

#[test]
fn full_signal_channel_drops_and_dropped_receiver_removes_the_match() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    let c = bus.connect();
    let unread = c.signals(MatchRule::new().member("Flood")).unwrap();
    let gone = c.signals(MatchRule::new().member("Gone")).unwrap();
    let sync = c.signals(MatchRule::new().member("Sync")).unwrap();
    drop(gone);

    for i in 0..SIGNAL_QUEUE + 10 {
        peer.emit(
            "/f",
            "org.example.I",
            "Flood",
            "u",
            vec![Value::U32(u32::try_from(i).unwrap())],
        )
        .unwrap();
    }
    peer.emit("/f", "org.example.I", "Gone", "", vec![])
        .unwrap();
    peer.emit("/f", "org.example.I", "Sync", "", vec![])
        .unwrap();
    sync.recv_timeout(WAIT).unwrap();

    // The reader never blocked: the queue holds the first SIGNAL_QUEUE, the rest were dropped.
    let got: Vec<_> = unread.try_iter().collect();
    assert_eq!(got.len(), SIGNAL_QUEUE);
    assert_eq!(got.first().unwrap().body, vec![Value::U32(0)]);

    // The dropped receiver's rule was removed from the bus. A bus call written after it orders the log.
    witty_dbus::name_has_owner(&c, "org.example.Svc").unwrap();
    let removed: Vec<_> = bus
        .log()
        .into_iter()
        .filter(|m| m.member.as_deref() == Some("RemoveMatch"))
        .map(|m| first_str(&m).to_owned())
        .collect();
    assert_eq!(removed, vec!["type='signal',member='Gone'".to_owned()]);
}

/// A unicast signal (destination = our unique name) reaches us whatever our match rules say, so a rule's
/// well-known sender must be checked locally against that name's current owner.
#[test]
fn well_known_sender_is_checked_against_its_current_owner() {
    const NAME: &str = "org.example.Notify";
    let bus = FakeBus::new();
    let first = bus.peer(NAME);
    let rogue = bus.connect();
    let c = bus.connect();
    let rx = c
        .signals(
            MatchRule::new()
                .sender(NAME)
                .interface("org.example.N")
                .member("Act"),
        )
        .unwrap();
    let sync = c.signals(MatchRule::new().member("Sync")).unwrap();
    let owners = name_owner_changes(&c, NAME).unwrap();

    // A signal sent straight to `c`, then a sync signal from the same sender: once the sync arrives, the
    // first was handled.
    let unicast = |from: &Connection, member: &str, text: &str| {
        let mut m = Message::signal("/n", "org.example.N", member);
        m.destination = Some(c.unique_name().to_owned());
        m.signature = sig("s");
        m.body = vec![Value::Str(text.into())];
        from.send(m).unwrap();
    };
    let synced = |from: &Connection| {
        unicast(from, "Sync", "");
        sync.recv_timeout(WAIT).unwrap();
    };

    unicast(&rogue, "Act", "forged");
    synced(&rogue);
    first
        .emit(
            "/n",
            "org.example.N",
            "Act",
            "s",
            vec![Value::Str("first".into())],
        )
        .unwrap();
    assert_eq!(first_str(&rx.recv_timeout(WAIT).unwrap()), "first");

    // The name moves to another connection: the old owner's signals stop counting, the new one's count.
    witty_dbus::release_name(first.connection(), NAME).unwrap();
    assert_eq!(
        owners.recv_timeout(WAIT).unwrap(),
        (Some(first.connection().unique_name().to_owned()), None)
    );
    let second = bus.peer(NAME);
    assert_eq!(
        owners.recv_timeout(WAIT).unwrap(),
        (None, Some(second.connection().unique_name().to_owned()))
    );
    unicast(first.connection(), "Act", "stale");
    synced(first.connection());
    unicast(&rogue, "Act", "forged again");
    synced(&rogue);
    second
        .emit(
            "/n",
            "org.example.N",
            "Act",
            "s",
            vec![Value::Str("second".into())],
        )
        .unwrap();
    assert_eq!(first_str(&rx.recv_timeout(WAIT).unwrap()), "second");
    assert!(rx.try_recv().is_err(), "nothing else was delivered");
}

/// While the name has no owner, nothing matches a rule naming it.
#[test]
fn well_known_sender_without_an_owner_matches_nothing() {
    let bus = FakeBus::new();
    let rogue = bus.connect();
    let c = bus.connect();
    let rx = c
        .signals(MatchRule::new().sender("org.example.Absent").member("Act"))
        .unwrap();
    let sync = c.signals(MatchRule::new().member("Sync")).unwrap();
    for member in ["Act", "Sync"] {
        let mut m = Message::signal("/n", "org.example.N", member);
        m.destination = Some(c.unique_name().to_owned());
        rogue.send(m).unwrap();
    }
    sync.recv_timeout(WAIT).unwrap();
    assert!(
        rx.try_recv().is_err(),
        "an unowned name's rule matched a signal"
    );
}
