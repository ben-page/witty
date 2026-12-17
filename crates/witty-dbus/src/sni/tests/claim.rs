//! A start that fails leaves the objects it did not export alone.

use super::*;

#[test]
fn a_failed_start_leaves_a_foreign_menu_bar_exported() {
    let bus = FakeBus::new();
    let c = bus.connect();
    c.export(MENU_PATH, Box::new(|_: &Message| Reply::empty()))
        .unwrap();
    let err = StatusNotifier::start(&c, &identity(), model(), no_events()).unwrap_err();
    assert!(
        matches!(&err, DbusError::PathInUse(p) if p == MENU_PATH),
        "{err:?}"
    );
    assert!(
        c.unexport(MENU_PATH),
        "the foreign /MenuBar is still exported"
    );
    assert!(!c.unexport(ITEM_PATH), "the item's own object is gone");
}
