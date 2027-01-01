//! The status notifier registration on a real daemon.

use super::*;

/// A connection owning `name` whose object at `path` answers every call with an empty reply, after forwarding
/// it to the returned channel.
fn recording_service(
    daemon: &Daemon,
    name: &str,
    path: &str,
) -> (Connection, mpsc::Receiver<Message>) {
    let c = daemon.connect();
    let (tx, rx) = mpsc::channel();
    c.export(
        path,
        Box::new(move |m: &Message| {
            tx.send(m.clone()).unwrap();
            Reply::empty()
        }),
    )
    .unwrap();
    assert_eq!(
        request_name(&c, name).unwrap(),
        RequestNameReply::PrimaryOwner
    );
    (c, rx)
}

fn open_overview() -> MenuItem {
    MenuItem::Action {
        id: 1,
        label: "Open Overview".into(),
        enabled: true,
        visible: true,
    }
}

#[test]
#[ignore = "needs dbus-daemon; run with --ignored"]
fn real_sni_registration() {
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    let daemon = Daemon::start();
    let (watcher, calls) = recording_service(&daemon, WATCHER, "/StatusNotifierWatcher");
    let app = daemon.connect();
    let (tx, events) = unbounded::<TrayEvent>();
    let model = TrayModel {
        tooltip: "Witty".into(),
        menu: vec![open_overview()],
        ..TrayModel::default()
    };
    let item = StatusNotifier::start(&app, &identity(), model, tx).unwrap();
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let register = calls.recv_timeout(WAIT).unwrap();
    assert_eq!(
        register.member.as_deref(),
        Some("RegisterStatusNotifierItem")
    );
    assert_eq!(register.body, vec![Value::Str(name.clone())]);
    assert_eq!(register.sender.as_deref(), Some(app.unique_name()));
    // The host side: read a property, click the icon and a menu entry, as a tray host does.
    let call = |path: &str, interface: &str, member: &str, sig: &str, body: Vec<Value>| {
        let mut m = Message::method_call(path, member);
        m.destination = Some(name.clone());
        m.interface = Some(interface.into());
        m.signature = Signature::parse(sig).unwrap();
        m.body = body;
        watcher.call(m, WAIT).unwrap()
    };
    let id = call(
        "/StatusNotifierItem",
        "org.freedesktop.DBus.Properties",
        "Get",
        "ss",
        vec![
            Value::Str("org.kde.StatusNotifierItem".into()),
            Value::Str("Id".into()),
        ],
    );
    assert_eq!(
        id.body,
        vec![Value::Variant(Box::new(Value::Str("example-app".into())))]
    );
    call(
        "/StatusNotifierItem",
        "org.kde.StatusNotifierItem",
        "Activate",
        "ii",
        vec![Value::I32(0), Value::I32(0)],
    );
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        TrayEvent::Activated { token: None }
    );
    let layout = call(
        "/MenuBar",
        "com.canonical.dbusmenu",
        "GetLayout",
        "iias",
        vec![
            Value::I32(0),
            Value::I32(-1),
            Value::Array(Signature::parse("s").unwrap(), vec![]),
        ],
    );
    assert_eq!(layout.signature.as_str(), "u(ia{sv}av)");
    call(
        "/MenuBar",
        "com.canonical.dbusmenu",
        "Event",
        "isvu",
        vec![
            Value::I32(1),
            Value::Str("clicked".into()),
            Value::Variant(Box::new(Value::I32(0))),
            Value::U32(0),
        ],
    );
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        TrayEvent::Menu { id: 1, token: None }
    );
    let ping = call(
        "/StatusNotifierItem",
        "org.freedesktop.DBus.Peer",
        "Ping",
        "",
        vec![],
    );
    assert_eq!(ping.body, Vec::<Value>::new());
    // Hidden, the watcher's daemon no longer sees the name; shown again, the item registers again.
    item.hide().unwrap();
    assert!(!name_has_owner(&watcher, &name).unwrap());
    item.show().unwrap();
    assert!(name_has_owner(&watcher, &name).unwrap());
    assert_eq!(
        calls.recv_timeout(WAIT).unwrap().member.as_deref(),
        Some("RegisterStatusNotifierItem")
    );
}

#[test]
#[ignore = "needs dbus-daemon; run with --ignored"]
fn real_tray_host_changes() {
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    const PATH: &str = "/StatusNotifierWatcher";
    let daemon = Daemon::start();
    let app = daemon.connect();
    let woken = tray_host_changes(&app).unwrap();
    let changed = || woken.recv_timeout(WAIT).unwrap();
    assert!(!tray_host_present(&app).unwrap());
    let watcher = daemon.connect();
    watcher
        .export(
            PATH,
            Box::new(|m: &Message| {
                let mut props = Properties::new();
                props.set(WATCHER, "IsStatusNotifierHostRegistered", Value::Bool(true));
                props.answer(m).unwrap_or_else(|| Reply::unknown_method(m))
            }),
        )
        .unwrap();
    request_name(&watcher, WATCHER).unwrap();
    changed();
    assert!(tray_host_present(&app).unwrap());
    for member in [
        "StatusNotifierHostRegistered",
        "StatusNotifierHostUnregistered",
    ] {
        watcher.emit(PATH, WATCHER, member, "", vec![]).unwrap();
        changed();
    }
    release_name(&watcher, WATCHER).unwrap();
    changed();
    assert!(!tray_host_present(&app).unwrap());
}
