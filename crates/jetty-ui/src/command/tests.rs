use jetty_config::Action;
use jetty_protocol::{TabView, TerminalId, WorkspaceId};

use super::*;

fn t(n: u64) -> TerminalId {
    TerminalId::from(n)
}

fn facts(focused: Option<u64>, alone: bool, workspace: Option<u64>) -> WindowFacts<'static> {
    WindowFacts {
        focused: focused.map(TerminalId::from),
        focused_alone: alone,
        workspace: workspace.map(WorkspaceId::from),
        ..WindowFacts::empty()
    }
}

#[test]
fn a_pane_moves_only_with_a_workspace_a_focus_and_company() {
    assert_eq!(facts(Some(3), false, Some(1)).movable_pane(), Some(t(3)));
    assert_eq!(facts(Some(3), true, Some(1)).movable_pane(), None);
    assert_eq!(facts(Some(3), false, None).movable_pane(), None);
    assert_eq!(facts(None, false, Some(1)).movable_pane(), None);
}

/// The actions `specs` do not name exactly once, with how many name each.
fn actions_without_one_spec(specs: &[CommandSpec]) -> Vec<(Action, usize)> {
    Action::ALL
        .iter()
        .map(|&a| (a, specs.iter().filter(|s| s.action == Some(a)).count()))
        .filter(|&(_, n)| n != 1)
        .collect()
}

#[test]
fn every_action_has_one_spec() {
    let specs: Vec<CommandSpec> = CommandId::ALL.iter().map(|id| *id.spec()).collect();
    assert_eq!(actions_without_one_spec(&specs), []);
    for &a in Action::ALL {
        let id = CommandId::for_action(a).unwrap_or_else(|| panic!("{a:?} has no command"));
        assert_eq!(id.spec().action, Some(a));
    }
    // Each id's spec is its own, and the list names each id once.
    for (i, &id) in CommandId::ALL.iter().enumerate() {
        assert_eq!(id.spec().id, id);
        assert!(!CommandId::ALL[..i].contains(&id), "{id:?} twice");
    }

    // The check catches two specs naming one action, and an action with none.
    let mut doubled = specs.clone();
    doubled.push(*CommandId::Copy.spec());
    assert_eq!(actions_without_one_spec(&doubled), [(Action::Copy, 2)]);
    let missing: Vec<CommandSpec> = specs
        .iter()
        .copied()
        .filter(|s| s.action != Some(Action::Paste))
        .collect();
    assert_eq!(actions_without_one_spec(&missing), [(Action::Paste, 0)]);
}

#[test]
fn specs_with_an_action_keep_action_all_order() {
    let in_table: Vec<Action> = CommandId::ALL
        .iter()
        .filter_map(|id| id.spec().action)
        .collect();
    assert_eq!(in_table, Action::ALL);
}

/// One tab holding `terms` (split when there are two).
fn tab(terms: &[u64]) -> TabView {
    let mut tab = TabView::default();
    if terms.len() > 1 {
        tab.layout
            .nodes
            .try_push(jetty_protocol::LayoutNode::Split {
                dir: jetty_protocol::SplitDir::Right,
                ratio: 0.5,
            })
            .expect("within the cap");
    }
    for &n in terms {
        tab.layout
            .nodes
            .try_push(jetty_protocol::LayoutNode::Leaf(t(n)))
            .expect("within the cap");
    }
    tab
}

#[test]
fn promote_pane_targets_the_keyboards_pane() {
    let tabs = [tab(&[1, 2])];
    let split = WindowFacts {
        focused: Some(t(1)),
        key_target: Some(t(1)),
        active_tab: Some(0),
        tabs: &tabs,
        has_workspace: true,
        workspace: Some(WorkspaceId::from(1)),
        ..WindowFacts::empty()
    };
    let promote = CommandId::PromotePane.spec();
    assert_eq!((promote.resolve)(&split), Some(Command::PromotePane(t(1))));
    // The scratch terminal holds the keyboard: nothing, not the pane under it.
    let scratch = WindowFacts {
        key_target: Some(t(99)),
        scratch_has_keys: true,
        has_scratch: true,
        ..split
    };
    assert_eq!((promote.resolve)(&scratch), None);
    assert_eq!(command_for_action(Action::PromotePane, &scratch), None);
    // A pane alone in its tab is no split pane.
    let alone = WindowFacts {
        focused_alone_in_tab: true,
        ..split
    };
    assert_eq!((promote.resolve)(&alone), None);
}

#[test]
fn a_refused_move_says_why() {
    let tabs = [tab(&[1])];
    let one = WindowFacts {
        focused: Some(t(1)),
        key_target: Some(t(1)),
        active_tab: Some(0),
        tabs: &tabs,
        has_workspace: true,
        workspace: Some(WorkspaceId::from(1)),
        ..WindowFacts::empty()
    };
    let to_window = CommandId::MoveTabToNewWindow.spec();
    assert_eq!((to_window.resolve)(&one), None);
    assert_eq!(
        (to_window.refusal)(&one),
        Some("This window has only one tab.")
    );
    // Two tabs: it moves, and nothing is refused.
    let two_tabs = [tab(&[1]), tab(&[2])];
    let two = WindowFacts {
        tabs: &two_tabs,
        ..one
    };
    assert_eq!(
        (to_window.resolve)(&two),
        Some(Command::MoveTabToNewWindow(0))
    );
    assert_eq!((to_window.refusal)(&two), None);
}

#[test]
fn only_the_lone_terminal_of_a_workspace_cannot_move() {
    assert!(only_terminal(&[tab(&[1])], t(1)));
    assert!(!only_terminal(&[tab(&[1, 2])], t(1)));
    assert!(!only_terminal(&[tab(&[1]), tab(&[2])], t(1)));
}

#[test]
fn alone_in_tab_is_per_tab() {
    let tabs = [tab(&[1]), tab(&[2, 3])];
    assert!(alone_in_tab(&tabs, t(1)));
    assert!(!alone_in_tab(&tabs, t(2)));
    assert!(!alone_in_tab(&tabs, t(9)));
}

#[test]
fn only_a_window_with_another_tab_lets_one_move() {
    assert!(only_tab(&[]));
    assert!(only_tab(&[tab(&[1])]));
    assert!(!only_tab(&[tab(&[1]), tab(&[2])]));
}
