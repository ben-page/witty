//! What a new menu tells the host: which entries changed, and which levels to read again.

use super::*;

/// Replaces `bar`'s menu with `items`.
fn replace(bar: &mut MenuBar, items: &[MenuItem]) -> Vec<MenuSignal> {
    bar.replace(Menu::build(items).unwrap())
}

/// The ids and properties of an `ItemsPropertiesUpdated`, which removes nothing.
fn updated(signal: &MenuSignal) -> Vec<(i32, Vec<(String, Value)>)> {
    assert_eq!(signal.member, "ItemsPropertiesUpdated");
    assert_eq!(signal.signature, "a(ia{sv})a(ias)");
    let [Value::Array(_, entries), Value::Array(removed_sig, removed)] = signal.body.as_slice()
    else {
        panic!("{signal:?}")
    };
    assert_eq!((removed_sig.as_str(), removed.len()), ("(ias)", 0));
    entries
        .iter()
        .map(|e| {
            let Value::Struct(fields) = e else {
                panic!("{e:?}")
            };
            // An entry is a layout node without its children.
            let mut fields = fields.clone();
            fields.push(Value::Array(Signature::fixed("v"), Vec::new()));
            let (id, props, _) = node(&Value::Struct(fields));
            (id, props)
        })
        .collect()
}

fn layout_updated(revision: u32, parent: i32) -> MenuSignal {
    MenuSignal {
        member: "LayoutUpdated",
        signature: "ui",
        body: vec![Value::U32(revision), Value::I32(parent)],
    }
}

fn revision(bar: &MenuBar) -> Value {
    let Reply::Ok(_, body) = get_layout(bar, 0, -1, &[]) else {
        panic!()
    };
    body[0].clone()
}

fn labelled(id: u32, label: &str, items: Vec<MenuItem>) -> MenuItem {
    MenuItem::Submenu {
        id,
        label: label.into(),
        visible: true,
        items,
    }
}

#[test]
fn the_same_menu_says_nothing() {
    let mut bar = bar(&sample());
    assert_eq!(replace(&mut bar, &sample()), []);
    assert_eq!(revision(&bar), Value::U32(1));
}

/// A host reads the text of an entry it holds only once, and again at `ItemsPropertiesUpdated` (#865).
#[test]
fn a_changed_entry_is_sent_with_all_its_properties_and_no_new_layout() {
    let before = [
        action(1, "Nothing needs you"),
        labelled(5, "api", vec![action(2, "t — Working"), action(3, "u")]),
    ];
    let after = [
        action(1, "1 needs you"),
        labelled(5, "api_2", vec![action(2, "t — Needs you"), action(3, "u")]),
    ];
    let mut bar = bar(&before);
    let signals = replace(&mut bar, &after);
    let [signal] = signals.as_slice() else {
        panic!("{signals:?}")
    };
    let text = |s: &str| ("label".to_owned(), Value::Str(s.into()));
    let flag = |name: &str| (name.to_owned(), Value::Bool(true));
    assert_eq!(
        updated(signal),
        [
            (
                1,
                vec![text("1 needs you"), flag("enabled"), flag("visible")]
            ),
            (
                5,
                vec![
                    text("api__2"),
                    flag("visible"),
                    ("children-display".into(), Value::Str("submenu".into())),
                ]
            ),
            (
                2,
                vec![text("t — Needs you"), flag("enabled"), flag("visible")]
            ),
        ]
    );
    assert_eq!(revision(&bar), Value::U32(1), "the layout is the same");
}

#[test]
fn hiding_an_entry_changes_a_property_and_not_the_layout() {
    let entry = |enabled, visible| MenuItem::Action {
        id: 1,
        label: "a".into(),
        enabled,
        visible,
    };
    let mut bar = bar(&[entry(true, true), action(2, "b")]);
    for (enabled, visible) in [(true, false), (true, true), (false, true)] {
        let signals = replace(&mut bar, &[entry(enabled, visible), action(2, "b")]);
        let [signal] = signals.as_slice() else {
            panic!("{signals:?}")
        };
        let changed = updated(signal);
        let [(1, props)] = changed.as_slice() else {
            panic!("{changed:?}")
        };
        assert_eq!(prop(props, "visible"), Some(&Value::Bool(visible)));
        assert_eq!(prop(props, "enabled"), Some(&Value::Bool(enabled)));
    }
}

#[test]
fn entries_that_come_go_or_move_are_a_new_layout() {
    let (a, b) = (action(1, "a"), action(2, "b"));
    let mut bar = bar(std::slice::from_ref(&a));
    for (revision, menu) in [
        (2, vec![a.clone(), b.clone()]),
        (3, vec![b.clone(), a]),
        (4, vec![b]),
    ] {
        // The properties of a new entry come with the layout.
        assert_eq!(replace(&mut bar, &menu), [layout_updated(revision, 0)]);
        assert_eq!(self::revision(&bar), Value::U32(revision));
    }
}

/// Plasma reads again only the level a signal names, and Ironbar takes the level of the last one for the menu.
#[test]
fn a_changed_submenu_is_named_before_the_root() {
    let menu = |first: Vec<MenuItem>, second: Vec<MenuItem>| {
        [
            labelled(5, "api", first),
            labelled(6, "docs", second),
            action(9, "last"),
        ]
    };
    let mut bar = bar(&menu(vec![action(1, "a")], vec![action(2, "b")]));
    assert_eq!(
        replace(
            &mut bar,
            &menu(vec![action(1, "a")], vec![action(2, "b"), action(3, "c")])
        ),
        [layout_updated(2, 6), layout_updated(2, 0)]
    );
    // An entry of a submenu that stays, and a submenu that is new: its entries come with it.
    let signals = replace(
        &mut bar,
        &[
            labelled(5, "api", vec![action(1, "z")]),
            labelled(7, "new", vec![action(4, "d")]),
        ],
    );
    let [entries, layout] = signals.as_slice() else {
        panic!("{signals:?}")
    };
    let ids: Vec<i32> = updated(entries).iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [1]);
    assert_eq!(*layout, layout_updated(3, 0));
}

#[test]
fn an_entry_of_another_sort_is_a_new_layout() {
    let mut bar = bar(&[action(1, "a")]);
    let signals = replace(&mut bar, &[labelled(1, "a", vec![])]);
    assert_eq!(signals.last(), Some(&layout_updated(2, 0)));
}
