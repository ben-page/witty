//! The introspection documents of the item and its menu.

use super::*;

/// The item's introspection document describes the attention properties with their types, and each icon signal once.
fn assert_attention_described(doc: &str) {
    for (name, ty) in [
        ("AttentionIconName", "s"),
        ("AttentionIconPixmap", "a(iiay)"),
        ("AttentionMovieName", "s"),
        ("OverlayIconName", "s"),
        ("IconThemePath", "s"),
        ("WindowId", "i"),
    ] {
        assert!(
            doc.contains(&format!(
                "<property name=\"{name}\" type=\"{ty}\" access=\"read\"/>"
            )),
            "{name} {ty}"
        );
    }
    for signal in [
        "NewIcon",
        "NewAttentionIcon",
        "NewOverlayIcon",
        "NewToolTip",
    ] {
        assert_eq!(
            doc.matches(&format!("<signal name=\"{signal}\"")).count(),
            1,
            "signal {signal} described once"
        );
    }
}

#[test]
fn introspection_describes_what_the_objects_answer() {
    let bus = FakeBus::new();
    let (_watcher, _calls) = watcher(&bus);
    let c = bus.connect();
    let host = bus.connect();
    let _item = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap();
    let xml = |path: &str| {
        let reply = call(
            &host,
            path,
            "org.freedesktop.DBus.Introspectable",
            "Introspect",
            "",
            vec![],
        )
        .unwrap();
        match reply.body.as_slice() {
            [Value::Str(xml)] => xml.clone(),
            other => panic!("{other:?}"),
        }
    };
    for (path, interface, methods) in [
        (
            ITEM_PATH,
            ITEM_INTERFACE,
            &[
                "Activate",
                "SecondaryActivate",
                "ContextMenu",
                "Scroll",
                "ProvideXdgActivationToken",
            ][..],
        ),
        (
            MENU_PATH,
            DBUSMENU_INTERFACE,
            &[
                "GetLayout",
                "GetGroupProperties",
                "GetProperty",
                "Event",
                "EventGroup",
                "AboutToShow",
                "AboutToShowGroup",
            ][..],
        ),
    ] {
        let doc = xml(path);
        assert!(doc.starts_with("<!DOCTYPE node"), "{doc}");
        for i in [
            interface,
            PROPERTIES_INTERFACE,
            "org.freedesktop.DBus.Introspectable",
            "org.freedesktop.DBus.Peer",
        ] {
            assert!(
                doc.contains(&format!("<interface name=\"{i}\">")),
                "{path}: {i}"
            );
        }
        for m in methods {
            assert!(
                doc.contains(&format!("<method name=\"{m}\"")),
                "{path}: {m}"
            );
        }
        // Every property the object serves is described with its type.
        let all = call(
            &host,
            path,
            PROPERTIES_INTERFACE,
            "GetAll",
            "s",
            vec![Value::Str(interface.into())],
        )
        .unwrap();
        let [Value::Dict(_, _, entries)] = all.body.as_slice() else {
            panic!()
        };
        assert_ne!(entries.len(), 0);
        for (k, v) in entries {
            let (Value::Str(k), Value::Variant(v)) = (k, v) else {
                panic!()
            };
            let sig = v.signature().unwrap();
            assert!(
                doc.contains(&format!(
                    "<property name=\"{k}\" type=\"{sig}\" access=\"read\"/>"
                )),
                "{path}: {k} {sig}"
            );
        }
        if path == ITEM_PATH {
            assert_attention_described(&doc);
        }
        let properties = doc.matches("<property ").count();
        assert_eq!(
            properties,
            entries.len(),
            "{path}: no property described that is not served"
        );
    }
}
