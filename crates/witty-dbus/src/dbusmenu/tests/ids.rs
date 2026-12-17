//! Item ids and which menus are refused.

use super::*;
use crate::DbusError;

#[test]
fn submenu_and_separator_ids_are_the_callers() {
    let bar = bar(sample());
    let Reply::Ok(sig, body) = get_layout(&bar, 0, -1, &[]) else {
        panic!()
    };
    assert_eq!(sig.as_str(), "u(ia{sv}av)");
    assert_eq!(body.first(), Some(&Value::U32(1)), "revision 1");
    let (root, root_props, children) = node(&body[1]);
    assert_eq!(root, 0);
    assert_eq!(
        prop(&root_props, "children-display"),
        Some(&Value::Str("submenu".into()))
    );
    let ids: Vec<i32> = children.iter().map(|c| node(c).0).collect();
    assert_eq!(ids[0], 1);
    assert_eq!(ids[3], 3);
    assert_eq!(ids[1], SUBMENU);
    assert_eq!(ids[2], SEPARATOR);
    let (_, sub_props, sub_children) = node(&children[1]);
    assert_eq!(
        prop(&sub_props, "children-display"),
        Some(&Value::Str("submenu".into()))
    );
    // dbusmenu reads `_` as a mnemonic mark: a literal one is doubled.
    assert_eq!(
        prop(&sub_props, "label"),
        Some(&Value::Str("my__project — window 3".into()))
    );
    assert_eq!(node(&sub_children[0]).0, 2);
    let (sep, sep_props, _) = node(&sub_children[1]);
    assert_eq!(sep, INNER_SEPARATOR);
    assert_eq!(
        prop(&sep_props, "type"),
        Some(&Value::Str("separator".into()))
    );
    let (_, header, _) = node(&children[0]);
    assert_eq!(prop(&header, "enabled"), Some(&Value::Bool(false)));
    assert_eq!(
        prop(&header, "label"),
        Some(&Value::Str("2 need you".into()))
    );
}

#[test]
fn invalid_menus_are_refused() {
    for (case, items) in [
        vec![action(0, "the root's id")],
        vec![action(MAX_MENU_ID + 1, "an id above the cap")],
        vec![action(1, "a"), action(1, "b")],
        // One id on two kinds, whatever the order and the nesting.
        vec![action(1, "a"), MenuItem::Separator { id: 1 }],
        vec![MenuItem::Separator { id: 1 }, action(1, "a")],
        vec![submenu(1, vec![]), MenuItem::Separator { id: 1 }],
        vec![submenu(1, vec![action(1, "a")])],
        vec![submenu(1, vec![]), submenu(1, vec![])],
        vec![MenuItem::Separator { id: 1 }, MenuItem::Separator { id: 1 }],
        vec![MenuItem::Separator { id: 0 }],
        vec![submenu(0, vec![])],
        vec![MenuItem::Separator {
            id: MAX_MENU_ID + 1,
        }],
        vec![submenu(MAX_MENU_ID + 1, vec![])],
        vec![submenu(u32::MAX, vec![])],
        (1..=u32::try_from(MAX_MENU_ITEMS).unwrap() + 1)
            .map(|id| MenuItem::Separator { id })
            .collect(),
        // A label too long for the GetLayout reply to fit in one message.
        vec![action(1, &"x".repeat(crate::MAX_MESSAGE))],
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            matches!(Menu::build(&items), Err(DbusError::InvalidValue(_))),
            "case {case}"
        );
    }
    let mut deep = vec![action(1, "leaf")];
    for level in 0..MAX_MENU_DEPTH {
        deep = vec![submenu(100 + u32::try_from(level).unwrap(), deep)];
    }
    assert!(matches!(
        Menu::build(&deep),
        Err(DbusError::InvalidValue(_))
    ));
    // One level less is fine, and so is the largest action id.
    let MenuItem::Submenu { items, .. } = &deep[0] else {
        panic!()
    };
    assert!(Menu::build(items).is_ok());
    assert!(Menu::build(&[action(MAX_MENU_ID, "max")]).is_ok());
    assert!(Menu::build(&[MenuItem::Separator { id: MAX_MENU_ID }]).is_ok());
    assert!(Menu::build(&[submenu(MAX_MENU_ID, vec![])]).is_ok());
}

#[test]
fn a_new_menu_bumps_the_revision_and_the_same_one_does_not() {
    let mut bar = bar(sample());
    let same = Menu::build(&sample()).unwrap();
    assert_eq!(bar.replace(sample(), same), None);
    let items = vec![action(1, "Only")];
    let menu = Menu::build(&items).unwrap();
    assert_eq!(bar.replace(items, menu), Some(2));
    let Reply::Ok(_, body) = get_layout(&bar, 0, -1, &[]) else {
        panic!()
    };
    assert_eq!(body[0], Value::U32(2));
}
