//! Names, signals and calls through a real daemon.

use super::*;

#[test]
#[ignore = "needs dbus-daemon; run with --ignored"]
fn real_hello_and_request_name() {
    let daemon = Daemon::start();
    let a = daemon.connect();
    assert!(a.unique_name().starts_with(':'), "{}", a.unique_name());
    assert_eq!(
        request_name(&a, "org.jetty.Test").unwrap(),
        RequestNameReply::PrimaryOwner
    );
    assert_eq!(
        request_name(&a, "org.jetty.Test").unwrap(),
        RequestNameReply::AlreadyOwner
    );
    // `open` parses the printed address (with its guid) and connects the same way.
    let b = Connection::open(&parse_addresses(&daemon.address).unwrap(), daemon.uid()).unwrap();
    assert_eq!(
        request_name(&b, "org.jetty.Test").unwrap(),
        RequestNameReply::Exists
    );
    release_name(&a, "org.jetty.Test").unwrap();
    assert_eq!(
        request_name(&b, "org.jetty.Test").unwrap(),
        RequestNameReply::PrimaryOwner
    );
}

#[test]
#[ignore = "needs dbus-daemon; run with --ignored"]
fn real_name_has_owner() {
    let daemon = Daemon::start();
    let a = daemon.connect();
    let watcher = daemon.connect();
    let changes = name_owner_changes(&watcher, "org.jetty.Owned").unwrap();
    assert!(!name_has_owner(&a, "org.jetty.Owned").unwrap());
    request_name(&a, "org.jetty.Owned").unwrap();
    assert!(name_has_owner(&watcher, "org.jetty.Owned").unwrap());
    let owner = a.unique_name().to_owned();
    assert_eq!(
        changes.recv_timeout(WAIT).unwrap(),
        (None, Some(owner.clone()))
    );
    a.close();
    assert_eq!(changes.recv_timeout(WAIT).unwrap(), (Some(owner), None));
    assert!(!name_has_owner(&watcher, "org.jetty.Owned").unwrap());
}

#[test]
#[ignore = "needs dbus-daemon; run with --ignored"]
fn real_signal_round_trip() {
    let daemon = Daemon::start();
    let listener = daemon.connect();
    let emitter = daemon.connect();
    let rx = listener
        .signals(
            MatchRule::new()
                .sender(emitter.unique_name())
                .interface("org.jetty.Test")
                .member("Ping")
                .arg0("hello"),
        )
        .unwrap();
    emitter
        .emit(
            "/t",
            "org.jetty.Test",
            "Ping",
            "su",
            vec![Value::Str("other".into()), Value::U32(1)],
        )
        .unwrap();
    emitter
        .emit(
            "/t",
            "org.jetty.Test",
            "Ping",
            "su",
            vec![Value::Str("hello".into()), Value::U32(2)],
        )
        .unwrap();
    let m = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(m.sender.as_deref(), Some(emitter.unique_name()));
    assert_eq!(m.path.as_deref(), Some("/t"));
    assert_eq!(m.body, vec![Value::Str("hello".into()), Value::U32(2)]);
}

#[test]
#[ignore = "needs dbus-daemon; run with --ignored"]
fn real_call_round_trip() {
    let daemon = Daemon::start();
    let server = daemon.connect();
    let mut props = Properties::new();
    props.set("org.jetty.Test", "Title", Value::Str("Jetty".into()));
    server.export("/props", Box::new(props)).unwrap();
    server
        .export(
            "/echo",
            Box::new(|m: &Message| Reply::Ok(m.signature.clone(), m.body.clone())),
        )
        .unwrap();
    let client = daemon.connect();

    let mut m = Message::method_call("/echo", "Echo");
    m.destination = Some(server.unique_name().into());
    m.interface = Some("org.jetty.Test".into());
    m.signature = Signature::parse("a{sv}").unwrap();
    let dict = Value::Dict(
        Signature::parse("s").unwrap(),
        Signature::parse("v").unwrap(),
        vec![(
            Value::Str("k".into()),
            Value::Variant(Box::new(Value::I64(-5))),
        )],
    );
    m.body = vec![dict.clone()];
    assert_eq!(client.call(m, WAIT).unwrap().body, vec![dict]);

    let mut get = Message::method_call("/props", "Get");
    get.destination = Some(server.unique_name().into());
    get.interface = Some("org.freedesktop.DBus.Properties".into());
    get.signature = Signature::parse("ss").unwrap();
    get.body = vec![
        Value::Str("org.jetty.Test".into()),
        Value::Str("Title".into()),
    ];
    assert_eq!(
        client.call(get, WAIT).unwrap().body,
        vec![Value::Variant(Box::new(Value::Str("Jetty".into())))]
    );
}

#[test]
#[ignore = "needs dbus-daemon; run with --ignored"]
fn real_well_known_sender_is_checked_against_its_owner() {
    let daemon = Daemon::start();
    let owner = daemon.connect();
    request_name(&owner, "org.jetty.Owner").unwrap();
    let rogue = daemon.connect();
    let listener = daemon.connect();
    let rx = listener
        .signals(MatchRule::new().sender("org.jetty.Owner").member("Act"))
        .unwrap();
    let sync = listener
        .signals(MatchRule::new().sender(rogue.unique_name()).member("Sync"))
        .unwrap();
    // The daemon delivers a signal addressed to `listener` whatever its rules say.
    for member in ["Act", "Sync"] {
        let mut m = Message::signal("/t", "org.jetty.Test", member);
        m.destination = Some(listener.unique_name().into());
        m.signature = Signature::parse("s").unwrap();
        m.body = vec![Value::Str("forged".into())];
        rogue.send(m).unwrap();
    }
    sync.recv_timeout(WAIT).unwrap();
    owner
        .emit(
            "/t",
            "org.jetty.Test",
            "Act",
            "s",
            vec![Value::Str("real".into())],
        )
        .unwrap();
    let m = rx.recv_timeout(WAIT).unwrap();
    assert_eq!(m.body, vec![Value::Str("real".into())]);
    assert_eq!(m.sender.as_deref(), Some(owner.unique_name()));
}
