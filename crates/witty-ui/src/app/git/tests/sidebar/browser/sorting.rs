//! Sorting the File Tree through the window.
use super::*;

fn sort_button(app: &ClientApp, label: &str) -> egui::Rect {
    app.ctx
        .read_response(egui::Id::unique(("tree-sort", label)))
        .expect(label)
        .rect
}

#[test]
fn tree_sort_footer_reorders_siblings_keeps_the_preview_and_saves_each_change() {
    let mut app = menus::board();
    click(&mut app, "File Tree");
    let root = reply(
        &mut app,
        None,
        &[("README", FILE), ("a.txt", FILE), ("src", DIR)],
    );
    click(&mut app, "src");
    let files = reply(
        &mut app,
        Some(root[2].clone()),
        &[("src/Z.rs", FILE), ("src/b.rs", FILE)],
    );
    click(&mut app, "b.rs");
    file_reply(&mut app, &files[1]);
    let saved = app.saves_to_channel();
    let order = |app: &mut ClientApp, names: [&str; 5]| {
        let out = app.frame(FrameIn::idle());
        text(&out, "fn main() {}");
        let mut last = 0.;
        for name in names {
            let rect = text(&out, name).1;
            assert!(rect.top() > last, "{name} out of order");
            last = rect.bottom();
        }
        assert!(sort_button(app, "Ignore case").top() > last);
    };
    order(&mut app, ["README", "a.txt", "src", "Z.rs", "b.rs"]);
    for (label, want) in [
        ("Ignore case", ["a.txt", "README", "src", "b.rs", "Z.rs"]),
        ("Folders first", ["src", "b.rs", "Z.rs", "a.txt", "README"]),
        ("Reverse order", ["src", "Z.rs", "b.rs", "README", "a.txt"]),
    ] {
        let button = sort_button(&app, label);
        point(&mut app, button.center(), PointerButton::Primary);
        order(&mut app, want);
        let states = app.saved_states(&saved);
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].tree_sort, app.client_state.tree_sort);
    }
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitRead { .. }))
    );
    click(&mut app, "Z.rs");
    file_reply(&mut app, &files[0]);
}

#[test]
fn tree_sort_reloads_paged_directories_with_the_remembered_order() {
    let mut app = menus::board();
    app.client_state.tree_sort.ignore_case = true;
    click(&mut app, "File Tree");
    directory_reply(&mut app, None, &[("a", FILE)], true);
    app.client_state.tree_sort.reverse = true;
    let root = directory_reply(&mut app, None, &[("z", DIR)], true);
    click(&mut app, "z");
    directory_reply(&mut app, Some(root[0].clone()), &[("z/n", FILE)], true);
    text(&app.frame(FrameIn::idle()), "n");
}

#[test]
fn tree_sort_reloads_a_paged_child_without_losing_its_parent_or_preview() {
    let (mut app, src) = root();
    click(&mut app, "src");
    let files = directory_reply(&mut app, Some(src.clone()), &[("src/a", FILE)], true);
    click(&mut app, "a");
    file_reply(&mut app, &files[0]);
    app.client_state.tree_sort.reverse = true;
    directory_reply(&mut app, Some(src), &[("src/z", FILE)], true);
    let out = app.frame(FrameIn::idle());
    for name in ["README", "src", "z", "fn main() {}"] {
        text(&out, name);
    }
}
