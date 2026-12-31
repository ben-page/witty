use witty_config::{Action, TabPosition, TabStyle};
use witty_protocol::{TabId, TabView, TerminalId, WorkspaceId};

use super::*;

fn t(n: u64) -> TerminalId {
    TerminalId::from(n)
}

fn facts(focused: Option<u64>, alone: bool, workspace: Option<u64>) -> WindowFacts<'static> {
    WindowFacts {
        focused: focused.map(TerminalId::from),
        focused_alone: alone,
        has_workspace: workspace.is_some(),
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
        .map(|&a| (a, specs.iter().filter(|s| s.action == a).count()))
        .filter(|&(_, n)| n != 1)
        .collect()
}

#[test]
fn every_action_has_one_spec() {
    let specs: Vec<CommandSpec> = CommandId::ALL.iter().map(|id| *id.spec()).collect();
    assert_eq!(actions_without_one_spec(&specs), []);
    for &a in Action::ALL {
        let id = CommandId::for_action(a).unwrap_or_else(|| panic!("{a:?} has no command"));
        assert_eq!(id.spec().action, a);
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
        .filter(|s| s.action != Action::Paste)
        .collect();
    assert_eq!(actions_without_one_spec(&missing), [(Action::Paste, 0)]);
}

#[test]
fn specs_with_an_action_keep_action_all_order() {
    let in_table: Vec<Action> = CommandId::ALL.iter().map(|id| id.spec().action).collect();
    assert_eq!(in_table, Action::ALL);
}

#[test]
fn a_binding_of_a_command_without_a_default_chord_runs_it() {
    let two = [tab(&[1]), tab(&[2])];
    let f = WindowFacts {
        has_workspace: true,
        workspace: Some(WorkspaceId::from(1)),
        active_tab: Some(TabId::from(1)),
        tabs: &two,
        ..WindowFacts::empty()
    };
    let runs = [
        (Action::ShowShortcuts, Command::ShowShortcuts),
        (Action::OpenUserGuides, Command::OpenUserGuides),
        (Action::ShowTabMarkers, Command::ShowTabMarkers),
        (Action::ShowAbout, Command::ShowAbout),
        (Action::SaveFontSize, Command::SaveFontSize),
        (
            Action::CloseOtherTabs,
            Command::CloseOtherTabs(TabId::from(1)),
        ),
        (Action::TabStyleWrap, Command::SetTabStyle(TabStyle::Wrap)),
        (
            Action::TabStyleScroll,
            Command::SetTabStyle(TabStyle::Scroll),
        ),
        (
            Action::TabPositionTop,
            Command::SetTabPosition(TabPosition::Top),
        ),
        (
            Action::TabPositionBottom,
            Command::SetTabPosition(TabPosition::Bottom),
        ),
    ];
    for (action, command) in runs {
        assert_eq!(command_for_action(action, &f), Some(command), "{action:?}");
    }
}

/// The palette's and Help's name for each action: pinned here so a spec's
/// `name` cannot drift.
const ACTION_NAMES: &[(Action, &str)] = &[
    (Action::NewTab, "New Tab"),
    (Action::OpenGit, "Git Client"),
    (Action::FileBrowser, "File Browser"),
    (Action::NewWindow, "New Window"),
    (Action::ClosePane, "Close Pane"),
    (Action::SplitRight, "Split Right"),
    (Action::SplitDown, "Split Down"),
    (Action::FocusLeft, "Focus Left"),
    (Action::FocusRight, "Focus Right"),
    (Action::FocusUp, "Focus Up"),
    (Action::FocusDown, "Focus Down"),
    (Action::NextTab, "Next Tab"),
    (Action::PrevTab, "Previous Tab"),
    (Action::Copy, "Copy"),
    (Action::Paste, "Paste"),
    (Action::PasteRaw, "Paste Raw"),
    (Action::ScrollPageUp, "Scroll Page Up"),
    (Action::ScrollPageDown, "Scroll Page Down"),
    (Action::FontBigger, "Font Bigger"),
    (Action::FontSmaller, "Font Smaller"),
    (Action::FontReset, "Font Reset"),
    (Action::SaveFontSize, "Save Font Size as Default"),
    (Action::SelectAll, "Select All"),
    (Action::CommandPalette, "Command Palette"),
    (Action::OpenSettings, "Open Settings"),
    (Action::ToggleScratch, "Toggle Scratch Terminal"),
    (Action::PromoteScratch, "Promote Scratch to Tab"),
    (Action::BroadcastInput, "Broadcast Input"),
    (Action::StackWith, "Stack with"),
    (Action::FloatPane, "Float"),
    (Action::PinPane, "Pin"),
    (Action::DockPane, "Dock"),
    (Action::ZoomPane, "Zoom Pane"),
    (Action::SwapLeft, "Swap Left"),
    (Action::SwapRight, "Swap Right"),
    (Action::SwapUp, "Swap Up"),
    (Action::SwapDown, "Swap Down"),
    (Action::PromotePane, "Promote Pane to Tab"),
    (Action::MoveTabToNewWindow, "Move Tab to New Window"),
    (Action::CloseWindow, "Close Window"),
    (Action::QuitAll, "Quit and End Everything"),
    (Action::ResizeMode, "Resize Panes"),
    (Action::ResizeLeft, "Resize Pane Left"),
    (Action::ResizeRight, "Resize Pane Right"),
    (Action::ResizeUp, "Resize Pane Up"),
    (Action::ResizeDown, "Resize Pane Down"),
    (Action::MenuMode, "Menu Mode"),
    (Action::ToggleWittyMode, "Toggle Witty Mode"),
    (Action::CloseTab, "Close Tab"),
    (Action::CloseOtherTabs, "Close Other Tabs"),
    (Action::RenameTab, "Rename Tab"),
    (Action::ReopenClosed, "Reopen Last Closed"),
    (Action::GoToTab1, "Go to Tab 1"),
    (Action::GoToTab2, "Go to Tab 2"),
    (Action::GoToTab3, "Go to Tab 3"),
    (Action::GoToTab4, "Go to Tab 4"),
    (Action::GoToTab5, "Go to Tab 5"),
    (Action::GoToTab6, "Go to Tab 6"),
    (Action::GoToTab7, "Go to Tab 7"),
    (Action::GoToTab8, "Go to Tab 8"),
    (Action::GoToLastTab, "Go to Last Tab"),
    (Action::MoveTabLeft, "Move Tab Left"),
    (Action::MoveTabRight, "Move Tab Right"),
    (Action::TabStyleWrap, "Tab Style: Wrap"),
    (Action::TabStyleScroll, "Tab Style: Scroll"),
    (Action::TabPositionTop, "Tab Position: Top"),
    (Action::TabPositionBottom, "Tab Position: Bottom"),
    (Action::NewWorkspace, "New Workspace…"),
    (Action::WorkspaceManager, "Workspace Manager"),
    (Action::AgentMessages, "Agent Messages"),
    (Action::SaveLayout, "Save Layout"),
    (Action::OpenLayout, "Open Layout"),
    (Action::RenameWorkspace, "Rename Workspace"),
    (Action::EndWorkspace, "End Workspace"),
    (Action::ToggleActivityPanel, "Toggle Activity Panel"),
    (Action::OpenOverview, "Open Overview"),
    (Action::Find, "Find"),
    (Action::SelectMode, "Select Mode"),
    (Action::QuickSelect, "Quick Select"),
    (Action::PreviousPrompt, "Previous Prompt"),
    (Action::NextPrompt, "Next Prompt"),
    (Action::PreviousFailedCommand, "Previous Failed Command"),
    (Action::ScrollCommandToTop, "Scroll Command to Top"),
    (Action::SelectCommandOutput, "Select Command Output"),
    (Action::CopyLastOutput, "Copy Last Output"),
    (Action::ShowShortcuts, "Keyboard Shortcuts"),
    (Action::OpenUserGuides, "User Guides"),
    (Action::ShowTabMarkers, "Tab markers"),
    (Action::ShowAbout, "About Witty"),
];

#[test]
fn the_palette_and_help_names_are_pinned() {
    let named: Vec<(Action, &str)> = Action::ALL
        .iter()
        .filter_map(|&a| Some((a, CommandId::for_action(a)?.spec().name)))
        .collect();
    assert_eq!(named, ACTION_NAMES);
}

/// One tab holding `terms` (split when there are two), named by its first
/// terminal's number.
fn tab(terms: &[u64]) -> TabView {
    let mut tab = TabView::default();
    tab.id = TabId::from(terms.first().copied().unwrap_or_default());
    if terms.len() > 1 {
        tab.layout_mut()
            .expect("terminal tab")
            .nodes
            .try_push(witty_protocol::LayoutNode::Split {
                dir: witty_protocol::SplitDir::Right,
                ratio: 0.5,
            })
            .expect("within the cap");
    }
    for &n in terms {
        tab.layout_mut()
            .expect("terminal tab")
            .nodes
            .try_push(witty_protocol::LayoutNode::Leaf(t(n)))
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
        active_tab: Some(TabId::from(1)),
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
        scratch_has_keyboard: true,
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
        active_tab: Some(TabId::from(1)),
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
        Some(Command::MoveTabToNewWindow(TabId::from(1)))
    );
    assert_eq!((to_window.refusal)(&two), None);
}

#[test]
fn only_the_lone_terminal_of_a_workspace_cannot_move() {
    let git = TabView {
        content: witty_protocol::TabContentView::Git {
            folder: None,
            source: None,
            page: witty_protocol::GitPageView::Auto,
        },
        ..TabView::default()
    };
    assert!(only_terminal(&[git.clone(), tab(&[1])], t(1)));
    assert!(!only_terminal(&[git], t(1)));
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
