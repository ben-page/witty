//! What closing tabs or a terminal ends, worked out before anything closes. Pure.

use crate::ids::{TabId, TerminalId};
use crate::model::Workspace;

/// What a close ends in one workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClosedBy {
    /// The closed tabs' terminals, or the closed terminal.
    pub terminals: Vec<TerminalId>,
    /// The scratch terminal, when the close leaves the workspace no tab: the workspace ends, and it with it.
    pub scratch: Option<TerminalId>,
}

impl Workspace {
    /// What closing `tabs` ends; those that are not this workspace's count for nothing.
    #[must_use]
    pub fn closing_tabs(&self, tabs: &[TabId]) -> ClosedBy {
        let (closed, kept): (Vec<_>, Vec<_>) = self.tabs.iter().partition(|t| tabs.contains(&t.id));
        ClosedBy {
            terminals: closed.iter().flat_map(|t| t.terminals()).collect(),
            scratch: self.scratch_if(!closed.is_empty() && kept.is_empty()),
        }
    }

    /// What closing terminal `t`, in a tab or the scratch terminal itself, ends; nothing when it is not this
    /// workspace's.
    #[must_use]
    pub fn closing_terminal(&self, t: TerminalId) -> ClosedBy {
        if !self.terminals().contains(&t) {
            return ClosedBy::default();
        }
        let last = matches!(self.tabs.as_slice(), [only] if only.terminals() == [t]);
        ClosedBy {
            terminals: vec![t],
            scratch: self.scratch_if(last),
        }
    }

    /// The scratch terminal when the close `empties` the workspace of tabs.
    fn scratch_if(&self, empties: bool) -> Option<TerminalId> {
        self.scratch.filter(|_| empties).map(|s| s.terminal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::WorkspaceId;
    use crate::layout::{Layout, SplitDir};
    use crate::model::{Scratch, Tab};

    fn t(n: u64) -> TerminalId {
        TerminalId::from(n)
    }

    fn tab(n: u64) -> TabId {
        TabId::from(n)
    }

    /// A workspace whose tabs hold these terminals (two terminals split), each tab with its first terminal's number,
    /// and scratch terminal 99.
    fn ws(tabs: &[&[u64]]) -> Workspace {
        let tabs = tabs
            .iter()
            .map(|terms| {
                let leaf = |n: u64| Layout::Leaf(t(n));
                let layout = match terms {
                    [a, b] => Layout::Split {
                        dir: SplitDir::Right,
                        ratio: 0.5,
                        a: Box::new(leaf(*a)),
                        b: Box::new(leaf(*b)),
                    },
                    _ => leaf(terms[0]),
                };
                Tab {
                    layers: Vec::new(),
                    id: tab(terms[0]),
                    content: crate::TabContent::Terminals {
                        layout,
                        focused: t(terms[0]),
                    },
                    custom_title: None,
                }
            })
            .collect();
        Workspace {
            id: WorkspaceId::from(1),
            name: "w".to_owned(),
            repo: None,
            directory: None,
            parked_in: None,
            renamed: false,
            tabs,
            active_tab: 0,
            shown_in: None,
            detached_at: None,
            scratch: Some(Scratch {
                terminal: t(99),
                shown: false,
            }),
        }
    }

    fn ends(terminals: &[u64], scratch: Option<u64>) -> ClosedBy {
        ClosedBy {
            terminals: terminals.iter().copied().map(t).collect(),
            scratch: scratch.map(t),
        }
    }

    #[test]
    fn closing_the_last_tab_ends_the_scratch_terminal() {
        assert_eq!(
            ws(&[&[1, 2]]).closing_tabs(&[tab(1)]),
            ends(&[1, 2], Some(99))
        );
        let two = ws(&[&[1], &[2]]);
        assert_eq!(two.closing_tabs(&[tab(1)]), ends(&[1], None));
        assert_eq!(
            two.closing_tabs(&[tab(2), tab(1)]),
            ends(&[1, 2], Some(99)),
            "both at once"
        );
    }

    #[test]
    fn tabs_of_another_workspace_end_nothing_here() {
        let one = ws(&[&[1]]);
        assert_eq!(one.closing_tabs(&[tab(7)]), ends(&[], None));
        assert_eq!(one.closing_tabs(&[]), ends(&[], None));
        assert_eq!(one.closing_tabs(&[tab(7), tab(1)]), ends(&[1], Some(99)));
        let none = ws(&[]);
        assert_eq!(none.closing_tabs(&[tab(7)]), ends(&[], None));
    }

    #[test]
    fn closing_the_last_pane_ends_the_scratch_terminal() {
        assert_eq!(ws(&[&[1]]).closing_terminal(t(1)), ends(&[1], Some(99)));
        assert_eq!(ws(&[&[1, 2]]).closing_terminal(t(1)), ends(&[1], None));
        assert_eq!(ws(&[&[1], &[2]]).closing_terminal(t(1)), ends(&[1], None));
        // Closing the scratch terminal itself ends only it.
        assert_eq!(ws(&[&[1]]).closing_terminal(t(99)), ends(&[99], None));
        // A terminal of another workspace.
        assert_eq!(ws(&[&[1]]).closing_terminal(t(5)), ends(&[], None));
    }
}
