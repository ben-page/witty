//! The item's properties as the host reads them, and the models it refuses.

use super::*;

#[test]
fn sni_properties_follow_set() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let sync = host.signals(MatchRule::new().member("Sync")).unwrap();
    let signals = host
        .signals(
            MatchRule::new()
                .sender(&item_name())
                .interface(ITEM_INTERFACE),
        )
        .unwrap();
    let item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    let changed = TrayModel {
        tooltip: "Jetty — 2 need you".into(),
        attention: true,
        ..model()
    };
    item.set(changed.clone()).unwrap();
    let mut members: Vec<(String, Vec<Value>)> = (0..2)
        .map(|_| {
            let m = signals.recv_timeout(WAIT).unwrap();
            (m.member.unwrap(), m.body)
        })
        .collect();
    members.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        members,
        vec![
            (
                "NewStatus".into(),
                vec![Value::Str("NeedsAttention".into())]
            ),
            ("NewToolTip".into(), vec![]),
        ]
    );
    assert_eq!(get(&host, "Status"), Value::Str("NeedsAttention".into()));
    assert_eq!(get(&host, "OverlayIconPixmap"), pixmaps(vec![]));
    let Value::Struct(tooltip) = get(&host, "ToolTip") else {
        panic!()
    };
    assert_eq!(
        tooltip.get(2),
        Some(&Value::Str("Jetty — 2 need you".into()))
    );
    // The same model again changes nothing: the next signal is the icon's, from the change after it.
    item.set(changed.clone()).unwrap();
    item.set(TrayModel {
        icon_pixmaps: vec![(1, vec![1, 2, 3, 4])],
        ..changed
    })
    .unwrap();
    let mut icon_signals: Vec<String> = (0..2)
        .map(|_| signals.recv_timeout(WAIT).unwrap().member.unwrap())
        .collect();
    icon_signals.sort();
    assert_eq!(icon_signals, ["NewAttentionIcon", "NewIcon"]);
    synced(&c, &sync);
    assert!(signals.try_recv().is_err(), "one signal per change");
    assert_eq!(
        get(&host, "IconPixmap"),
        pixmaps(vec![pixmap(1, &[1, 2, 3, 4])])
    );
}

#[test]
fn the_identity_given_is_what_the_server_sees() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    let seen = |host: &Connection| ["Id", "Title"].map(|name| get(host, name));
    let given = [
        Value::Str("example-app".into()),
        Value::Str("Example App".into()),
    ];
    assert_eq!(seen(&host), given);
    // A change of model leaves the identity as given.
    item.set(TrayModel {
        attention: true,
        tooltip: "changed".into(),
        ..model()
    })
    .unwrap();
    assert_eq!(get(&host, "Status"), Value::Str("NeedsAttention".into()));
    assert_eq!(seen(&host), given);
}

#[test]
fn the_attention_icon_is_the_normal_icon() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let sync = host.signals(MatchRule::new().member("Sync")).unwrap();
    let signals = host
        .signals(
            MatchRule::new()
                .sender(&item_name())
                .interface(ITEM_INTERFACE),
        )
        .unwrap();
    let needs = TrayModel {
        attention: true,
        ..model()
    };
    let item = StatusNotifier::start(&c, &identity(), needs.clone(), no_events()).unwrap();
    let icon: Vec<u8> = (0..16).collect();
    // Each of the six, read alone.
    assert_eq!(get(&host, "Status"), Value::Str("NeedsAttention".into()));
    assert_eq!(get(&host, "AttentionIconName"), Value::Str(String::new()));
    assert_eq!(get(&host, "IconName"), Value::Str(String::new()));
    assert_eq!(
        get(&host, "AttentionIconPixmap"),
        pixmaps(vec![pixmap(2, &icon)])
    );
    assert_eq!(get(&host, "AttentionMovieName"), Value::Str(String::new()));
    assert_eq!(get(&host, "OverlayIconName"), Value::Str(String::new()));
    assert_eq!(get(&host, "IconThemePath"), Value::Str(String::new()));
    assert_eq!(get(&host, "WindowId"), Value::I32(0));
    // GetAll lists them.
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
    for name in [
        "AttentionIconName",
        "AttentionIconPixmap",
        "AttentionMovieName",
        "OverlayIconName",
        "IconThemePath",
        "WindowId",
    ] {
        assert!(
            entries.iter().any(|(k, _)| *k == Value::Str(name.into())),
            "GetAll lacks {name}"
        );
    }
    // The status going to Active and back leaves the attention icon in place.
    item.set(model()).unwrap();
    assert_eq!(get(&host, "Status"), Value::Str("Active".into()));
    assert_eq!(
        get(&host, "AttentionIconPixmap"),
        pixmaps(vec![pixmap(2, &icon)])
    );
    item.set(needs.clone()).unwrap();
    assert_eq!(
        get(&host, "AttentionIconPixmap"),
        pixmaps(vec![pixmap(2, &icon)])
    );
    // A change of the icon emits NewAttentionIcon beside NewIcon; drain the status signals first.
    while signals.try_recv().is_ok() {}
    item.set(TrayModel {
        icon_pixmaps: vec![(1, vec![1, 2, 3, 4])],
        ..needs.clone()
    })
    .unwrap();
    let mut members: Vec<String> = (0..2)
        .map(|_| signals.recv_timeout(WAIT).unwrap().member.unwrap())
        .collect();
    members.sort();
    assert_eq!(members, ["NewAttentionIcon", "NewIcon"]);
    synced(&c, &sync);
    assert!(signals.try_recv().is_err(), "one signal per change");
    assert_eq!(
        get(&host, "AttentionIconPixmap"),
        pixmaps(vec![pixmap(1, &[1, 2, 3, 4])])
    );
    // A model with no icon pixmaps serves an empty attention pixmap list.
    item.set(TrayModel {
        icon_pixmaps: Vec::new(),
        ..needs
    })
    .unwrap();
    assert_eq!(get(&host, "AttentionIconPixmap"), pixmaps(vec![]));
    assert_eq!(get(&host, "IconPixmap"), pixmaps(vec![]));
}

#[test]
fn invalid_models_are_refused() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let bad_menu = TrayModel {
        menu: vec![action(0, "root id")],
        ..model()
    };
    assert!(matches!(
        StatusNotifier::start(&c, &identity(), bad_menu.clone(), no_events()),
        Err(DbusError::InvalidValue(_))
    ));
    assert!(
        !name_has_owner(&host, &item_name()).unwrap(),
        "nothing was started"
    );
    let item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    for (case, bad) in [
        bad_menu,
        TrayModel {
            icon_pixmaps: vec![(2, vec![0; 15])],
            ..model()
        },
        TrayModel {
            icon_pixmaps: vec![(MAX_PIXMAP_SIZE + 1, vec![])],
            ..model()
        },
        // One side above 128: its `ay` would hold more than MAX_ARRAY bytes, which no message may carry.
        TrayModel {
            icon_pixmaps: vec![(129, vec![0; 129 * 129 * 4])],
            ..model()
        },
        // A tooltip too long for the GetAll reply to fit in one message.
        TrayModel {
            tooltip: "x".repeat(crate::MAX_MESSAGE),
            ..model()
        },
        // Each pixmap is valid; together they are too many bytes for one message.
        TrayModel {
            icon_pixmaps: vec![(128, vec![0; 128 * 128 * 4]), (128, vec![0; 128 * 128 * 4])],
            ..model()
        },
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            matches!(item.set(bad), Err(DbusError::InvalidValue(_))),
            "case {case}"
        );
    }
    assert_eq!(
        get(&host, "IconPixmap"),
        pixmaps(vec![pixmap(2, &(0..16).collect::<Vec<u8>>())])
    );
}

#[test]
fn the_largest_accepted_pixmap_is_served() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    let side = MAX_PIXMAP_SIZE;
    let bytes: Vec<u8> = (0..side * side * 4).map(|i| (i % 251) as u8).collect();
    item.set(TrayModel {
        icon_pixmaps: vec![(side, bytes.clone())],
        ..model()
    })
    .unwrap();
    assert_eq!(
        get(&host, "IconPixmap"),
        pixmaps(vec![pixmap(i32::try_from(side).unwrap(), &bytes)])
    );
}
