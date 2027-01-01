//! What a screen reader gets of the Overview: the window's name, the rows with their role, name and status, and the
//! focus on the row the arrow keys select.

use egui::accesskit::{Node, NodeId, Role, TreeUpdate};
use egui::{Key, Modifiers};

use super::ClientApp;
use super::overview_tests::{with_overview, with_two_cards};
use super::test_support::FrameIn;
use crate::test_events::press_with;
use crate::window_title::window_title;

fn tree(app: &mut ClientApp, input: FrameIn) -> TreeUpdate {
    app.ctx.enable_accesskit();
    let out = app.frame(input.after(0.1));
    out.platform_output.accesskit_update.expect("a tree")
}

fn key(app: &mut ClientApp, key: Key) -> TreeUpdate {
    tree(app, FrameIn::new(vec![press_with(key, Modifiers::NONE)]));
    tree(app, FrameIn::idle())
}

fn node(tree: &TreeUpdate, id: NodeId) -> Option<&Node> {
    tree.nodes.iter().find(|(n, _)| *n == id).map(|(_, n)| n)
}

/// The rows in the list's order.
fn rows(tree: &TreeUpdate) -> Vec<&Node> {
    let lists: Vec<_> = tree
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::List && n.label() == Some("Terminals"))
        .collect();
    let [(_, list)] = lists[..] else {
        panic!("one list, not {}", lists.len())
    };
    list.children()
        .iter()
        .filter_map(|id| node(tree, *id))
        .collect()
}

fn names(tree: &TreeUpdate) -> Vec<&str> {
    let rows = rows(tree);
    assert!(rows.iter().all(|n| n.role() == Role::ListItem));
    rows.iter().map(|n| n.label().unwrap_or_default()).collect()
}

/// The name of what a reader takes as focused.
fn focused(tree: &TreeUpdate) -> Option<&str> {
    let holder = node(tree, tree.focus)?;
    let id = holder.active_descendant().unwrap_or(tree.focus);
    node(tree, id)
        .expect("the focused node is in the tree")
        .label()
}

#[test]
fn the_rows_of_the_workspace_view_say_what_they_show() {
    let mut app = with_two_cards();
    let tree = tree(&mut app, FrameIn::idle());
    assert_eq!(
        names(&tree),
        [
            "witty, workspace, this window",
            "zsh, Quiet",
            "zsh, Done",
            "docs, workspace, detached",
            "zsh, Quiet",
        ]
    );
}

#[test]
fn the_focus_follows_the_selection() {
    let mut app = with_two_cards();
    let mut seen = Vec::new();
    for k in [Key::Home, Key::ArrowDown, Key::ArrowDown, Key::ArrowUp] {
        let tree = key(&mut app, k);
        let chosen: Vec<_> = rows(&tree)
            .iter()
            .filter(|n| n.is_selected() == Some(true))
            .filter_map(|n| n.label().map(str::to_owned))
            .collect();
        let name = focused(&tree).unwrap_or_default().to_owned();
        assert_eq!(chosen, [name.as_str()], "{k:?}");
        seen.push(name);
    }
    assert_eq!(
        seen,
        [
            "witty, workspace, this window",
            "zsh, Quiet",
            "zsh, Done",
            "zsh, Quiet"
        ]
    );
}

#[test]
fn keys_that_go_elsewhere_take_the_focus_off_the_rows() {
    let mut app = with_two_cards();
    let on_row = Some("witty, workspace, this window");
    assert_eq!(focused(&key(&mut app, Key::Home)), on_row);
    // The row menu, then the toolbar.
    assert_ne!(focused(&key(&mut app, Key::Menu)), on_row);
    assert_eq!(focused(&key(&mut app, Key::Escape)), on_row);
    let next = press_with(Key::Tab, Modifiers::CTRL);
    tree(&mut app, FrameIn::new(vec![next]));
    assert_ne!(focused(&tree(&mut app, FrameIn::idle())), on_row);
}

#[test]
fn a_heading_says_its_count_and_that_it_is_folded() {
    let mut app = with_overview();
    let tree = tree(&mut app, FrameIn::idle());
    let names = names(&tree);
    assert!(names.contains(&"Done, 1"), "{names:?}");
    assert!(names.contains(&"Quiet, 1, folded"), "{names:?}");
    assert!(names.contains(&"zsh, Done, witty"), "{names:?}");
}

#[test]
fn the_window_has_its_title_as_its_name() {
    let mut app = with_overview();
    let title = window_title(app.mirror.workspace().map(|w| w.name.as_str()));
    let tree = tree(&mut app, FrameIn::idle());
    let root = tree.tree.as_ref().expect("a tree").root;
    assert_eq!(
        node(&tree, root).and_then(Node::label),
        Some(title.as_str())
    );
}
