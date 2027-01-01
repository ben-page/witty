//! The menu's ids, layout, properties and clicks, without a bus.
use super::*;

fn action(id: u32, label: &str) -> MenuItem {
    MenuItem::Action {
        id,
        label: label.into(),
        enabled: true,
        visible: true,
    }
}

/// The caller's ids of `sample()`'s submenu and separators.
const SUBMENU: i32 = 40;
const INNER_SEPARATOR: i32 = 41;
const SEPARATOR: i32 = 42;

fn sample() -> Vec<MenuItem> {
    vec![
        MenuItem::Action {
            id: 1,
            label: "2 need you".into(),
            enabled: false,
            visible: true,
        },
        MenuItem::Submenu {
            id: SUBMENU.cast_unsigned(),
            label: "my_project — window 3".into(),
            visible: true,
            items: vec![
                action(2, "claude — Needs you"),
                MenuItem::Separator {
                    id: INNER_SEPARATOR.cast_unsigned(),
                },
            ],
        },
        MenuItem::Separator {
            id: SEPARATOR.cast_unsigned(),
        },
        action(3, "Open Overview"),
    ]
}

fn submenu(id: u32, items: Vec<MenuItem>) -> MenuItem {
    MenuItem::Submenu {
        id,
        label: "s".into(),
        visible: true,
        items,
    }
}

fn call(member: &str, sig: &str, body: Vec<Value>) -> Message {
    let mut m = Message::method_call(MENU_PATH, member);
    m.interface = Some(DBUSMENU_INTERFACE.into());
    m.signature = Signature::parse(sig).unwrap();
    m.body = body;
    m
}

fn names(list: &[&str]) -> Value {
    Value::Array(
        Signature::fixed("s"),
        list.iter().map(|s| Value::Str((*s).into())).collect(),
    )
}

fn get_layout(bar: &MenuBar, parent: i32, depth: i32, props: &[&str]) -> Reply {
    bar.answer(
        &call(
            "GetLayout",
            "iias",
            vec![Value::I32(parent), Value::I32(depth), names(props)],
        ),
        &mut Vec::new(),
    )
}

fn bar(items: &[MenuItem]) -> MenuBar {
    MenuBar::new(Menu::build(items).unwrap())
}

/// A layout node as `(id, properties, children)`.
fn node(v: &Value) -> (i32, Vec<(String, Value)>, Vec<Value>) {
    let Value::Struct(fields) = v else {
        panic!("{v:?}")
    };
    let [
        Value::I32(id),
        Value::Dict(_, _, props),
        Value::Array(sig, children),
    ] = fields.as_slice()
    else {
        panic!("{fields:?}")
    };
    assert_eq!(sig.as_str(), "v");
    let props = props
        .iter()
        .map(|(k, v)| {
            let (Value::Str(k), Value::Variant(v)) = (k, v) else {
                panic!("{k:?}")
            };
            (k.clone(), (**v).clone())
        })
        .collect();
    let children = children
        .iter()
        .map(|c| match c {
            Value::Variant(c) => (**c).clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    (*id, props, children)
}

fn prop<'a>(props: &'a [(String, Value)], name: &str) -> Option<&'a Value> {
    props.iter().find(|(k, _)| k == name).map(|(_, v)| v)
}

mod changes;
mod clicks;
mod ids;
mod layout;
