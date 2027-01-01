//! The menu's layout and its click events.

use super::*;

/// The whole menu's layout, from the host.
fn layout(host: &Connection) -> Vec<Value> {
    menu_call(
        host,
        "GetLayout",
        "iias",
        vec![
            Value::I32(0),
            Value::I32(-1),
            Value::Array(Signature::fixed("s"), vec![]),
        ],
    )
    .unwrap()
    .body
}

/// `(id, label, children)` of each layout node in `items` (an `av` of `(ia{sv}av)`).
fn children(items: &[Value]) -> Vec<(i32, Option<Value>, Vec<Value>)> {
    items
        .iter()
        .map(|c| {
            let Value::Variant(c) = c else { panic!() };
            let Value::Struct(f) = &**c else { panic!() };
            let (Some(Value::I32(id)), Some(Value::Dict(_, _, props)), Some(Value::Array(_, kids))) =
                (f.first(), f.get(1), f.get(2))
            else {
                panic!("{f:?}")
            };
            let label = props
                .iter()
                .find(|(k, _)| *k == Value::Str("label".into()))
                .map(|(_, v)| v.clone());
            (*id, label, kids.clone())
        })
        .collect()
}

#[test]
fn menu_layout_and_click() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let sync = host.signals(MatchRule::new().member("Sync")).unwrap();
    let layouts = host
        .signals(
            MatchRule::new()
                .sender(&item_name())
                .path(MENU_PATH)
                .member("LayoutUpdated"),
        )
        .unwrap();
    let (tx, events) = unbounded::<TrayEvent>();
    let item = StatusNotifier::start(&c, &identity(), model(), tx).unwrap();
    let body = layout(&host);
    assert_eq!(body.first(), Some(&Value::U32(1)));
    let label = |s: &str| Some(Value::Variant(Box::new(Value::Str(s.into()))));
    let Value::Struct(fields) = &body[1] else {
        panic!("{body:?}")
    };
    let Some(Value::Array(_, items)) = fields.get(2) else {
        panic!("{fields:?}")
    };
    let root = children(items);
    assert_eq!(root.len(), 3);
    assert_eq!(root[0].1, label("work — window 1"));
    assert_eq!(root[1].1, None, "a separator has no label");
    assert_eq!((root[2].0, root[2].1.clone()), (2, label("Open Overview")));
    let submenu_id = root[0].0;
    assert_eq!((submenu_id, root[1].0), (7, 8), "the caller's ids");
    let sub = children(&root[0].2);
    assert_eq!(
        (sub[0].0, sub[0].1.clone()),
        (1, label("claude — Needs you"))
    );
    // Clicks: a submenu or separator reports nothing; an action reports its id.
    event(&host, submenu_id).unwrap();
    event(&host, root[1].0).unwrap();
    event(&host, 1).unwrap();
    assert_eq!(
        events.recv_timeout(WAIT).unwrap(),
        TrayEvent::Menu { id: 1, token: None }
    );
    assert!(events.try_recv().is_err());
    // A new menu bumps the revision and says so.
    item.set(TrayModel {
        menu: vec![action(1, "Only")],
        ..model()
    })
    .unwrap();
    let m = layouts.recv_timeout(WAIT).unwrap();
    assert_eq!(m.body, vec![Value::U32(2), Value::I32(0)]);
    assert_eq!(layout(&host).first(), Some(&Value::U32(2)));
    // The same menu again does not.
    item.set(TrayModel {
        menu: vec![action(1, "Only")],
        ..model()
    })
    .unwrap();
    synced(&c, &sync);
    assert!(layouts.try_recv().is_err(), "an unchanged menu is silent");
    // The menu's own properties.
    let version = call(
        &host,
        MENU_PATH,
        PROPERTIES_INTERFACE,
        "Get",
        "ss",
        vec![
            Value::Str(DBUSMENU_INTERFACE.into()),
            Value::Str("Version".into()),
        ],
    )
    .unwrap();
    assert_eq!(version.body, vec![Value::Variant(Box::new(Value::U32(3)))]);
}

/// A host that opened the menu once reads an entry's text again only at `ItemsPropertiesUpdated` (#865).
#[test]
fn a_changed_label_reaches_the_host_without_a_new_layout() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let sync = host.signals(MatchRule::new().member("Sync")).unwrap();
    let signals = host
        .signals(MatchRule::new().sender(&item_name()).path(MENU_PATH))
        .unwrap();
    let item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    let before = layout(&host);
    let mut changed = model();
    let Some(MenuItem::Submenu { items, .. }) = changed.menu.first_mut() else {
        panic!()
    };
    *items = vec![action(1, "claude — Working")];
    item.set(changed.clone()).unwrap();
    let m = signals.recv_timeout(WAIT).unwrap();
    assert_eq!(m.member.as_deref(), Some("ItemsPropertiesUpdated"));
    assert_eq!(m.interface.as_deref(), Some(DBUSMENU_INTERFACE));
    let [Value::Array(_, entries), Value::Array(_, removed)] = m.body.as_slice() else {
        panic!("{:?}", m.body)
    };
    assert_eq!(removed.as_slice(), []);
    let [Value::Struct(entry)] = entries.as_slice() else {
        panic!("{entries:?}")
    };
    assert_eq!(entry.first(), Some(&Value::I32(1)));
    let after = layout(&host);
    assert_ne!(after, before, "the host reads the new text too");
    assert_eq!(after.first(), before.first(), "at the same revision");
    item.set(changed).unwrap();
    synced(&c, &sync);
    assert!(signals.try_recv().is_err(), "nothing else was sent");
}
