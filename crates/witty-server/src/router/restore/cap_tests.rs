//! Which of a saved workspace's terminals count toward the cap the restore warns about.

use witty_core::{
    MAX_SPLIT_DEPTH, MAX_WORKSPACE_TERMINALS, SavedPane, SavedTab, SavedTerminal, SavedWorkspace,
    SplitDir,
};

use super::restorable_terminals;

/// A tab whose tree is a chain `depth` splits deep: `depth + 1` terminals.
pub(in crate::router) fn chain(depth: usize) -> SavedTab {
    let mut tree = SavedPane::Leaf(SavedTerminal::default());
    for _ in 0..depth {
        tree = SavedPane::Split {
            dir: SplitDir::Down,
            ratio: 0.5,
            a: Box::new(SavedPane::Leaf(SavedTerminal::default())),
            b: Box::new(tree),
        };
    }
    SavedTab {
        layers: Vec::new(),
        id: None,
        content: witty_core::TabContent::Terminals {
            layout: tree,
            focused: 0,
        },
        custom_title: None,
    }
}

pub(in crate::router) fn workspace(tabs: Vec<SavedTab>, scratch: bool) -> SavedWorkspace {
    SavedWorkspace {
        id: None,
        name: "deep".into(),
        renamed: false,
        directory: None,
        repo: None,
        tabs,
        active_tab: 0,
        scratch: scratch.then(SavedTerminal::default),
        shown: false,
    }
}

/// Tabs deeper than the split limit are skipped by the restore, so their terminals never count: a workspace of
/// such tabs past the cap in all is not over it.
#[test]
fn only_the_tabs_a_restore_brings_back_count() {
    let deep = MAX_WORKSPACE_TERMINALS / (MAX_SPLIT_DEPTH + 2) + 1;
    let mut tabs = vec![chain(MAX_SPLIT_DEPTH)];
    tabs.extend(std::iter::repeat_n(chain(MAX_SPLIT_DEPTH + 1), deep));
    let sw = workspace(tabs, true);
    let saved: usize = sw.tabs.iter().map(|t| t.terminals().len()).sum::<usize>() + 1;
    assert!(
        saved > MAX_WORKSPACE_TERMINALS,
        "saved past the cap: {saved}"
    );

    assert_eq!(restorable_terminals(&sw), MAX_SPLIT_DEPTH + 1 + 1);
    assert_eq!(restorable_terminals(&workspace(vec![chain(0)], false)), 1);
}
