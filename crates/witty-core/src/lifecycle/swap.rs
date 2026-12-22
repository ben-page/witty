//! Exchanging panes inside a single terminal tab.
use super::{Effect, Model};
use crate::{Layout, TabContent, TabId, TerminalId, WorkspaceId};

impl Model {
    /// Exchanges the positions of two terminals in the active tab. Focus
    /// stays with the same terminal and the split geometry does not change.
    /// A stale workspace, inactive tab, equal ids or either terminal missing
    /// from that tab leaves the model untouched.
    pub fn swap_panes(
        &mut self,
        ws: WorkspaceId,
        tab: TabId,
        first: TerminalId,
        second: TerminalId,
    ) -> Vec<Effect> {
        checked!(self, {
            if first != second
                && let Some(wk) = self.workspaces.get_mut(&ws)
                && let Some(active) = wk.tabs.get_mut(wk.active_tab)
                && active.id == tab
                && let TabContent::Terminals { layout, .. } = &mut active.content
                && let (Some(a), Some(b)) = positions(layout, first, second)
            {
                std::mem::swap(a, b);
                return vec![Effect::WorkspaceChanged(ws)];
            }
            Vec::new()
        })
    }
}

/// Borrow both leaves before mutating either. Every terminal occurs once
/// (model invariant 5), so the two matches can be in any pair of subtrees.
fn positions(
    tree: &mut Layout,
    first: TerminalId,
    second: TerminalId,
) -> (Option<&mut TerminalId>, Option<&mut TerminalId>) {
    match tree {
        Layout::Leaf(id) => {
            if *id == first {
                (Some(id), None)
            } else if *id == second {
                (None, Some(id))
            } else {
                (None, None)
            }
        }
        Layout::Split { a, b, .. } => {
            let left = positions(a, first, second);
            let right = positions(b, first, second);
            (left.0.or(right.0), left.1.or(right.1))
        }
    }
}

impl Model {
    /// Change one member of a terminal tab still active in the requesting workspace.
    pub fn arrange_pane(
        &mut self,
        ws: WorkspaceId,
        tab: TabId,
        term: TerminalId,
        action: crate::PaneAction,
    ) -> Vec<Effect> {
        checked!(self, {
            if let Some(wk) = self.workspaces.get_mut(&ws)
                && let Some(active) = wk.tabs.get_mut(wk.active_tab)
                && active.id == tab
                && active.configure_pane(term, action)
            {
                return vec![Effect::WorkspaceChanged(ws)];
            }
            Vec::new()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle::test_support::{first_terminal, spawned, w};
    use crate::{GitTab, SplitDir, UnixSeconds};

    // Two uneven columns, each split at a different height.
    fn nested() -> (Model, WorkspaceId, TabId, [TerminalId; 4]) {
        let mut model = Model::new(vec![]);
        let (ws, _) = model.attach_window(w(1)).unwrap();
        let tab = model.workspace(ws).unwrap().tabs[0].id;
        let a = first_terminal(&model, ws);
        let c = spawned(&model.split(ws, a, SplitDir::Right, None))[0];
        let b = spawned(&model.split(ws, a, SplitDir::Down, None))[0];
        let d = spawned(&model.split(ws, c, SplitDir::Down, None))[0];
        model.set_ratio(ws, tab, a, c, 0.6);
        model.set_ratio(ws, tab, a, b, 0.3);
        model.set_ratio(ws, tab, c, d, 0.75);
        model.set_title(b, "build".into());
        model.focus(ws, b);
        (model, ws, tab, [a, b, c, d])
    }

    #[test]
    fn swaps_across_uneven_splits_keep_focus_and_restore_exactly() {
        let (mut model, ws, tab, [a, b, c, d]) = nested();
        let before = model.saved_layout();
        assert_eq!(
            model.swap_panes(ws, tab, b, c),
            [Effect::WorkspaceChanged(ws)]
        );
        let swapped = &model.workspace(ws).unwrap().tabs[0];
        assert_eq!(swapped.terminals(), [a, c, b, d]);
        assert_eq!(swapped.focused(), Some(b));
        assert_eq!(model.terminal(b).unwrap().title, "build");
        let expected = swapped.clone();
        let mut restored = Model::new(vec![]);
        restored.restore(
            model.saved_layout(),
            &[a, b, c, d],
            &|_, _| None,
            UnixSeconds(12),
        );
        assert_eq!(restored.workspace(ws).unwrap().tabs, [expected]);
        assert_eq!(restored.detached(), [ws]);
        restored.attach_window_to(w(2), ws).unwrap();
        assert_eq!(
            restored.swap_panes(ws, tab, c, b),
            [Effect::WorkspaceChanged(ws)]
        );
        assert_eq!(restored.saved_layout(), before);
    }

    #[test]
    fn swapping_siblings_preserves_focus_elsewhere_and_promotes_the_same_terminal() {
        let (mut model, ws, tab, [a, b, c, d]) = nested();
        model.swap_panes(ws, tab, c, d);
        let swapped = &model.workspace(ws).unwrap().tabs[0];
        assert_eq!(swapped.terminals(), [a, b, d, c]);
        assert_eq!(swapped.focused(), Some(b));
        assert_eq!(model.promote_pane(ws, c), [Effect::WorkspaceChanged(ws)]);
        let tabs = &model.workspace(ws).unwrap().tabs;
        assert_eq!(tabs[0].terminals(), [a, b, d]);
        assert_eq!(tabs[1].layout(), Some(&Layout::leaf(c)));
    }

    #[test]
    fn a_tied_edge_after_a_close_swaps_the_first_neighbor_without_moving_the_split() {
        use crate::{FocusDir, Rect};
        let (mut model, ws, tab, [a, b, c, d]) = nested();
        model.close_terminal(c, UnixSeconds(1));
        model.set_ratio(ws, tab, a, b, 0.5);
        model.focus(ws, d);
        let area = Rect {
            x: 0.,
            y: 0.,
            w: 1000.,
            h: 800.,
        };
        let resized = Rect {
            w: 768.,
            h: 400.,
            ..area
        };
        let before = model.workspace(ws).unwrap().tabs[0]
            .layout()
            .unwrap()
            .clone();
        let neighbor = before.neighbor(d, FocusDir::Left, area).unwrap();
        assert_eq!(neighbor, a);
        model.swap_panes(ws, tab, d, neighbor);
        let after = model.workspace(ws).unwrap().tabs[0].layout().unwrap();
        assert_eq!(after.neighbor(d, FocusDir::Right, resized), Some(a));
        for bounds in [area, resized] {
            let mut expected = before.rects(bounds);
            expected[0].0 = d;
            expected[2].0 = a;
            assert_eq!(after.rects(bounds), expected);
        }
    }

    #[test]
    fn stale_swaps_never_change_either_terminal_or_fall_back_to_current_tab() {
        let (mut model, ws, tab, [a, b, c, d]) = nested();
        let (other, _) = model.attach_window(w(2)).unwrap();
        let foreign = first_terminal(&model, other);
        let scratch = spawned(&model.toggle_scratch(ws, None))[0];
        model.close_terminal(c, UnixSeconds(3));
        model.promote_pane(ws, d);
        let other_tab = model.workspace(ws).unwrap().tabs[1].id;
        let before = model.saved_layout();
        assert_eq!(model.swap_panes(ws, tab, a, b), []);
        assert_eq!(model.saved_layout(), before);
        model.focus(ws, a);
        let before = model.saved_layout();
        for (owner, target, first, second) in [
            (ws, tab, a, a),
            (ws, tab, c, a),
            (ws, tab, a, c),
            (ws, tab, scratch, b),
            (ws, tab, b, d),
            (ws, tab, foreign, b),
            (other, tab, a, b),
            (ws, other_tab, a, b),
            (ws, TabId::from(0), a, b),
            (WorkspaceId::from(0), tab, a, b),
        ] {
            assert_eq!(model.swap_panes(owner, target, first, second), []);
            assert_eq!(model.saved_layout(), before);
        }
        model.open_git(ws, GitTab::new(None, Some(a)), false);
        let wk = model.workspace(ws).unwrap();
        let git = wk.tabs[wk.active_tab].id;
        let before = model.saved_layout();
        assert_eq!(model.swap_panes(ws, git, a, b), []);
        assert_eq!(model.saved_layout(), before);
    }
}
