//! The item's registration with the watcher, its hide and show, and its release of the bus on drop.

use super::*;

#[test]
fn sni_registers_with_the_watcher() {
    let bus = FakeBus::new();
    let (_watcher, calls) = watcher(&bus);
    let c = bus.connect();
    let _item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    assert_registered(&calls, &c);
    let host = bus.connect();
    assert!(name_has_owner(&host, &item_name()).unwrap());
    let reply = call(
        &host,
        ITEM_PATH,
        PROPERTIES_INTERFACE,
        "GetAll",
        "s",
        vec![Value::Str(ITEM_INTERFACE.into())],
    )
    .unwrap();
    let [Value::Dict(_, _, entries)] = reply.body.as_slice() else {
        panic!("{:?}", reply.body)
    };
    let prop = |name: &str| {
        entries
            .iter()
            .find(|(k, _)| *k == Value::Str(name.into()))
            .map_or_else(|| panic!("no property {name}"), |(_, v)| v.clone())
    };
    let variant = |v: Value| Value::Variant(Box::new(v));
    assert_eq!(
        prop("Category"),
        variant(Value::Str("ApplicationStatus".into()))
    );
    assert_eq!(prop("Id"), variant(Value::Str("example-app".into())));
    assert_eq!(prop("Title"), variant(Value::Str("Example App".into())));
    assert_eq!(prop("Status"), variant(Value::Str("Active".into())));
    // No icon theme name: Plasma draws a named icon in preference to the pixmaps (#356).
    assert_eq!(prop("IconName"), variant(Value::Str(String::new())));
    assert_eq!(
        prop("AttentionIconName"),
        variant(Value::Str(String::new()))
    );
    assert_eq!(prop("AttentionIconPixmap"), prop("IconPixmap"));
    assert_eq!(prop("ItemIsMenu"), variant(Value::Bool(false)));
    assert_eq!(prop("Menu"), variant(Value::Path("/MenuBar".into())));
    let icon: Vec<u8> = (0..16).collect();
    assert_eq!(prop("IconPixmap"), variant(pixmaps(vec![pixmap(2, &icon)])));
    assert_eq!(prop("OverlayIconPixmap"), variant(pixmaps(vec![])));
    assert_eq!(
        prop("ToolTip"),
        variant(Value::Struct(vec![
            Value::Str(String::new()),
            pixmaps(vec![]),
            Value::Str("Witty".into()),
            Value::Str(String::new()),
        ]))
    );
}

#[test]
fn sni_reregisters_when_the_watcher_restarts() {
    let bus = FakeBus::new();
    let c = bus.connect();
    // No watcher yet: the item starts anyway and registers once one appears.
    let _item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    let (first, calls) = ready_watcher(&bus);
    assert_registered(&calls, &c);
    // The host restarts: the name goes away, then a new owner takes it.
    close_watcher(&bus.connect(), &first);
    let (_second, calls) = ready_watcher(&bus);
    assert_registered(&calls, &c);
}

#[test]
fn a_tray_host_needs_a_watcher_with_a_registered_host() {
    /// A watcher on `bus` whose host-registered property is `registered`.
    fn watcher_with_host(bus: &FakeBus, registered: bool) -> FakePeer {
        let peer = bus.peer(WATCHER_NAME);
        let mut props = Properties::new();
        props.set(WATCHER_NAME, HOST_REGISTERED, Value::Bool(registered));
        peer.handle(WATCHER_PATH, move |m: &Message| {
            props.answer(m).unwrap_or_else(|| Reply::unknown_method(m))
        });
        peer
    }
    let bus = FakeBus::new();
    let c = bus.connect();
    assert!(!tray_host_present(&c).unwrap(), "no watcher");
    let w = watcher_with_host(&bus, false);
    assert!(!tray_host_present(&c).unwrap(), "a watcher with no host");
    close_watcher(&c, w.connection());
    let w = watcher_with_host(&bus, true);
    assert!(tray_host_present(&c).unwrap(), "a watcher with a host");
    close_watcher(&c, w.connection());
    // A watcher that does not answer the property is an error, not a host.
    let bare = bus.peer(WATCHER_NAME);
    bare.handle(WATCHER_PATH, |m: &Message| Reply::unknown_method(m));
    assert!(tray_host_present(&c).is_err());
}

#[test]
fn hide_releases_the_name_until_show() {
    let bus = FakeBus::new();
    let (first, calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    assert_registered(&calls, &c);
    item.hide().unwrap();
    assert!(!name_has_owner(&host, &item_name()).unwrap());
    item.hide().unwrap();
    // The host restarts while the item is hidden; showing it registers with the new watcher.
    close_watcher(&host, first.connection());
    let (_restarted, restarted_calls) = ready_watcher(&bus);
    item.show().unwrap();
    assert!(name_has_owner(&host, &item_name()).unwrap());
    assert_registered(&restarted_calls, &c);
    // The objects stayed exported while hidden, and answer.
    assert_eq!(get(&host, "Id"), Value::Str("example-app".into()));
}

#[test]
fn dropping_the_item_releases_its_name_and_objects() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    drop(item);
    // The release sent on drop expects no reply; the bus handles one connection's messages in order, so a call
    // from the same connection is answered after it.
    assert!(!name_has_owner(&c, &item_name()).unwrap());
    let mut ping = Message::method_call(ITEM_PATH, "Activate");
    ping.destination = Some(c.unique_name().into());
    ping.interface = Some(ITEM_INTERFACE.into());
    match host.call(ping, WAIT) {
        Err(DbusError::Remote { name, .. }) => assert_eq!(name, error_name::UNKNOWN_OBJECT),
        other => panic!("{other:?}"),
    }
    // A new item can start on the same connection.
    let _again = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
}

#[test]
fn a_new_watcher_is_registered_with_only_while_the_item_is_shown() {
    let bus = FakeBus::new();
    let (_watcher, calls) = watcher(&bus);
    let c = bus.connect();
    let name = item_name();
    // `register` waits for the watcher's reply, and the watcher records the call before it replies: once
    // `watcher_appeared` returns, any registration it made is already on the channel.
    watcher_appeared(&c, &name, &Mutex::new(false));
    assert!(calls.try_recv().is_err(), "hidden: no registration");
    watcher_appeared(&c, &name, &Mutex::new(true));
    assert_registered(&calls, &c);
}

#[test]
fn dropping_never_waits_for_a_registration_in_flight() {
    let bus = FakeBus::new();
    let c = bus.connect();
    let item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    // A watcher that takes the registration call and never answers it.
    let silent = bus.connect();
    let (tx, calls) = unbounded();
    silent
        .export(
            WATCHER_PATH,
            Box::new(move |m: &Message| {
                tx.send(m.clone()).unwrap();
                Reply::Ignore
            }),
        )
        .unwrap();
    request_name(&silent, WATCHER_NAME).unwrap();
    calls.recv_timeout(WAIT).unwrap();
    // The watching thread now waits up to WATCHER_TIMEOUT (5 s) for the answer, holding the shown lock.
    let started = std::time::Instant::now();
    drop(item);
    assert!(
        started.elapsed() < WATCHER_TIMEOUT / 2,
        "drop waited {:?}",
        started.elapsed()
    );
}
