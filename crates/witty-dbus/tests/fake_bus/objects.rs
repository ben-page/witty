//! Exported objects: their methods, properties, the standard peer calls and the names the bus lists.

use super::*;

#[test]
fn exported_object_answers_and_unknown_method_is_an_error() {
    let bus = FakeBus::new();
    let c = bus.connect();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&calls);
    c.export(
        "/obj",
        Box::new(move |m: &Message| {
            seen.lock().unwrap().push(m.serial);
            match m.member.as_deref() {
                Some("Echo") => Reply::Ok(m.signature.clone(), m.body.clone()),
                _ => Reply::unknown_method(m),
            }
        }),
    )
    .unwrap();
    assert!(matches!(
        c.export("/obj", Box::new(|m: &Message| Reply::unknown_method(m))),
        Err(DbusError::PathInUse(_))
    ));

    let caller = bus.connect();
    let to_c = |path: &str, member: &str| call_to(c.unique_name(), path, "org.example.I", member);
    let reply = caller
        .call(with_str(to_c("/obj", "Echo"), "hi"), WAIT)
        .unwrap();
    assert_eq!(first_str(&reply), "hi");

    let err = caller.call(to_c("/obj", "Nope"), WAIT).unwrap_err();
    assert!(
        matches!(&err, DbusError::Remote { name, .. } if name == error_name::UNKNOWN_METHOD),
        "{err:?}"
    );
    let err = caller.call(to_c("/missing", "Echo"), WAIT).unwrap_err();
    assert!(
        matches!(&err, DbusError::Remote { name, .. } if name == error_name::UNKNOWN_OBJECT),
        "{err:?}"
    );

    // A call flagged no-reply runs the handler but is never answered, not even with an error.
    let mut quiet = with_str(to_c("/obj", "Echo"), "shh");
    quiet.no_reply = true;
    let quiet_serial = caller.send(quiet).unwrap();
    let mut quiet_missing = to_c("/missing", "Echo");
    quiet_missing.no_reply = true;
    let missing_serial = caller.send(quiet_missing).unwrap();
    // Calls are handled in order: once this one is answered, the quiet ones were handled.
    caller
        .call(with_str(to_c("/obj", "Echo"), "sync"), WAIT)
        .unwrap();
    assert!(calls.lock().unwrap().contains(&quiet_serial));
    let answered: Vec<_> = bus
        .log()
        .into_iter()
        .filter(|m| m.sender.as_deref() == Some(c.unique_name()))
        .filter_map(|m| m.reply_serial)
        .collect();
    assert!(!answered.contains(&quiet_serial), "{answered:?}");
    assert!(!answered.contains(&missing_serial), "{answered:?}");
}

#[test]
fn properties_get_and_get_all() {
    let bus = FakeBus::new();
    let c = bus.connect();
    let mut props = Properties::new();
    assert!(props.set("org.example.I", "Name", Value::Str("witty".into())));
    assert!(props.set("org.example.I", "Count", Value::U32(3)));
    assert!(
        !props.set("org.example.I", "Count", Value::U32(3)),
        "an unchanged value is not a change"
    );
    c.export("/p", Box::new(props)).unwrap();

    let caller = bus.connect();
    let props_call = |member: &str, body: Vec<Value>, s: &str| {
        let mut m = call_to(
            c.unique_name(),
            "/p",
            "org.freedesktop.DBus.Properties",
            member,
        );
        m.signature = sig(s);
        m.body = body;
        caller.call(m, WAIT)
    };
    let s = |v: &str| Value::Str(v.into());

    let got = props_call("Get", vec![s("org.example.I"), s("Name")], "ss").unwrap();
    assert_eq!(got.signature, sig("v"));
    assert_eq!(got.body, vec![Value::Variant(Box::new(s("witty")))]);

    let all = props_call("GetAll", vec![s("org.example.I")], "s").unwrap();
    assert_eq!(all.signature, sig("a{sv}"));
    assert_eq!(
        all.body,
        vec![Value::Dict(
            sig("s"),
            sig("v"),
            vec![
                (s("Count"), Value::Variant(Box::new(Value::U32(3)))),
                (s("Name"), Value::Variant(Box::new(s("witty")))),
            ]
        )]
    );

    let remote = |r: Result<Message, DbusError>| match r {
        Err(DbusError::Remote { name, .. }) => name,
        other => panic!("expected a remote error, got {other:?}"),
    };
    assert_eq!(
        remote(props_call("Get", vec![s("org.example.I"), s("Nope")], "ss")),
        error_name::UNKNOWN_PROPERTY
    );
    assert_eq!(
        remote(props_call("Get", vec![s("org.example.J"), s("Name")], "ss")),
        error_name::UNKNOWN_INTERFACE
    );
    assert_eq!(
        remote(props_call(
            "Set",
            vec![
                s("org.example.I"),
                s("Name"),
                Value::Variant(Box::new(s("x")))
            ],
            "ssv"
        )),
        error_name::PROPERTY_READ_ONLY
    );
    assert_eq!(
        remote(props_call("Get", vec![s("org.example.I")], "s")),
        error_name::INVALID_ARGS
    );
}

#[test]
fn a_panicking_handler_is_answered_failed_and_the_next_call_still_works() {
    let bus = FakeBus::new();
    let c = bus.connect();
    c.export(
        "/boom",
        Box::new(|m: &Message| {
            assert!(
                m.member.as_deref() != Some("Panic"),
                "the handler panics on purpose"
            );
            Reply::empty()
        }),
    )
    .unwrap();
    let caller = bus.connect();
    let to_c = |member: &str| call_to(c.unique_name(), "/boom", "org.example.I", member);
    let err = caller.call(to_c("Panic"), WAIT).unwrap_err();
    assert!(
        matches!(&err, DbusError::Remote { name, .. } if name == error_name::FAILED),
        "{err:?}"
    );
    caller.call(to_c("Fine"), WAIT).unwrap();
}

#[test]
fn peer_ping_and_machine_id_are_answered_on_any_path() {
    let bus = FakeBus::new();
    let server = bus.connect();
    let (handler, calls) = recording_echo();
    server.export("/obj", Box::new(handler)).unwrap();
    let client = bus.connect();
    for path in ["/obj", "/nowhere", "/"] {
        let ping = call_to(
            server.unique_name(),
            path,
            "org.freedesktop.DBus.Peer",
            "Ping",
        );
        let reply = client.call(ping, WAIT).unwrap();
        assert_eq!(reply.kind, MessageType::MethodReturn, "Ping on {path}");
        assert_eq!(reply.body, Vec::<Value>::new());
    }
    assert!(
        calls.try_recv().is_err(),
        "the object's handler never saw Ping"
    );
    let id = call_to(
        server.unique_name(),
        "/nowhere",
        "org.freedesktop.DBus.Peer",
        "GetMachineId",
    );
    // A machine without a machine id gets an error, never a made-up id.
    match client.call(id, WAIT) {
        Ok(reply) => {
            let id = first_str(&reply);
            assert_eq!(id.len(), 32, "{id}");
            assert!(id.bytes().all(|b| b.is_ascii_hexdigit()), "{id}");
        }
        Err(DbusError::Remote { name, .. }) => assert_eq!(name, error_name::FAILED),
        Err(e) => panic!("{e:?}"),
    }
    let other = call_to(
        server.unique_name(),
        "/nowhere",
        "org.freedesktop.DBus.Peer",
        "Nope",
    );
    match client.call(other, WAIT) {
        Err(DbusError::Remote { name, .. }) => assert_eq!(name, error_name::UNKNOWN_METHOD),
        other => panic!("{other:?}"),
    }
}

#[test]
fn activatable_names_are_listed() {
    let bus = FakeBus::new();
    let c = bus.connect();
    assert_eq!(
        witty_dbus::list_activatable_names(&c).unwrap(),
        vec!["org.freedesktop.DBus".to_owned()],
        "the bus itself is always activatable"
    );
    bus.set_activatable(&["org.freedesktop.Notifications", "org.example.Other"]);
    let names = witty_dbus::list_activatable_names(&c).unwrap();
    assert_eq!(
        names,
        [
            "org.freedesktop.DBus",
            "org.freedesktop.Notifications",
            "org.example.Other"
        ]
    );
    // Activatable is not owned: nobody owns the name until it is called.
    assert!(!witty_dbus::name_has_owner(&c, "org.freedesktop.Notifications").unwrap());
    let call = bus
        .log()
        .into_iter()
        .rfind(|m| m.member.as_deref() == Some("ListActivatableNames"))
        .unwrap();
    assert_eq!(call.interface.as_deref(), Some("org.freedesktop.DBus"));
}
