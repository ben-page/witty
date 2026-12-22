//! Materializing reviewed layouts in fresh workspaces.

use super::{Effect, Model};
use crate::{
    Launch, Layout, SplitDir, Tab, TabContent, TerminalId, UnixSeconds, WindowId, WorkspaceId,
    valid_template_shape,
};

/// A layout resolved from current profiles, for one explicit launch only.
#[derive(Debug, Clone)]
pub enum LaunchNode {
    /// One fresh terminal.
    Pane {
        /// Current profile settings, resolved at review time.
        launch: Launch,
        /// Reviewed stack or floating membership.
        layer: Option<crate::PaneLayer>,
        /// The reviewed folder.
        cwd: Option<String>,
    },
    /// Both children follow the split in reading order.
    Split {
        /// Placement of the second child.
        dir: SplitDir,
        /// Fraction of space for the first child.
        ratio: f32,
    },
}

impl Model {
    /// Open a reviewed forest of terminal tabs, making the first tab and its
    /// first pane active. Validate the entire structure before moving the window.
    pub fn switch_to_layout(
        &mut self,
        window: WindowId,
        nodes: Vec<LaunchNode>,
        now: UnixSeconds,
    ) -> Option<(WorkspaceId, Vec<Effect>)> {
        checked!(self, {
            let previous = self.shown_workspace(window)?;
            if !valid_template_shape(nodes.iter().map(|n| match n {
                LaunchNode::Split { ratio, .. } => Some(*ratio),
                LaunchNode::Pane { .. } => None,
            })) {
                return None;
            }
            self.detach_workspace(previous, now);
            let ws = self.create_workspace(Some(window), None);
            let mut fx = Vec::new();
            let mut tabs = Vec::new();
            let mut nodes = nodes.into_iter();
            while nodes.len() > 0 {
                let mut layers = Vec::new();
                let (layout, mut focused) = self.template_tree(&mut nodes, &mut fx, &mut layers)?;
                if let Some((_, crate::PaneLayer::Stack { group, active: false })) =
                    layers.iter().find(|(t, _)| *t == focused)
                    && let Some((t, _)) = layers.iter().find(|(_, layer)| {
                        matches!(layer, crate::PaneLayer::Stack { group: g, active: true } if g == group)
                    })
                {
                    focused = *t;
                }
                let mut tab = Tab {
                    layers,
                    id: self.ids.next(),
                    content: TabContent::Terminals { layout, focused },
                    custom_title: None,
                };
                tab.normalize_layers();
                tabs.push(tab);
            }
            self.workspaces.get_mut(&ws)?.tabs = tabs;
            fx.extend([
                Effect::WorkspaceChanged(ws),
                Effect::WorkspaceChanged(previous),
            ]);
            Some((ws, fx))
        })
    }

    // The forest has already been checked for depth and complete children.
    fn template_tree(
        &mut self,
        nodes: &mut impl Iterator<Item = LaunchNode>,
        fx: &mut Vec<Effect>,
        layers: &mut Vec<(TerminalId, crate::PaneLayer)>,
    ) -> Option<(Layout, TerminalId)> {
        match nodes.next()? {
            LaunchNode::Pane { launch, cwd, layer } => {
                let id = self.spawn_info(cwd.clone(), &launch);
                if let Some(l) = layer {
                    layers.push((id, l));
                }
                fx.push(Effect::SpawnTerminal { id, launch, cwd });
                Some((Layout::Leaf(id), id))
            }
            LaunchNode::Split { dir, ratio } => {
                let (a, focus) = self.template_tree(nodes, fx, layers)?;
                let (b, _) = self.template_tree(nodes, fx, layers)?;
                Some((
                    Layout::Split {
                        dir,
                        ratio,
                        a: Box::new(a),
                        b: Box::new(b),
                    },
                    focus,
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Model, test_support::w};
    use crate::{Launch, LaunchNode, SplitDir, UnixSeconds};

    fn pane(name: &str) -> LaunchNode {
        let launch = Launch {
            profile: Some(name.into()),
            ..Launch::default()
        };
        LaunchNode::Pane {
            layer: None,
            launch,
            cwd: Some(format!("/{name}")),
        }
    }

    #[test]
    fn templates_create_fresh_ids_and_refuse_malformed_trees_before_detaching() {
        let mut model = Model::new(vec![]);
        let (initial, _) = model.attach_window(w(1)).unwrap();
        let split = LaunchNode::Split {
            dir: SplitDir::Right,
            ratio: 0.62,
        };
        for bad in [
            vec![],
            vec![split.clone(), pane("one")],
            vec![
                LaunchNode::Split {
                    dir: SplitDir::Down,
                    ratio: f32::NAN,
                },
                pane("a"),
                pane("b"),
            ],
        ] {
            assert!(model.switch_to_layout(w(1), bad, UnixSeconds(1)).is_none());
            assert_eq!(model.workspace(initial).unwrap().shown_in, Some(w(1)));
        }
        let template = vec![split, pane("one"), pane("two"), pane("three")];
        let (ws, _) = model
            .switch_to_layout(w(1), template.clone(), UnixSeconds(2))
            .unwrap();
        let view = model.workspace(ws).unwrap();
        let ids = view.terminals();
        assert_eq!(view.tabs.len(), 2);
        assert_eq!(view.tabs[0].terminals(), ids[..2]);
        assert!(
            matches!(view.tabs[0].layout(), Some(crate::Layout::Split {ratio,..}) if (*ratio-0.62).abs()<f32::EPSILON)
        );
        assert_eq!(model.terminal(ids[1]).unwrap().cwd.path(), Some("/two"));
        let (second, _) = model
            .switch_to_layout(w(1), template, UnixSeconds(3))
            .unwrap();
        assert!(
            model
                .workspace(second)
                .unwrap()
                .terminals()
                .iter()
                .all(|id| !ids.contains(id))
        );
        assert_eq!(model.workspace(ws).unwrap().shown_in, None);
    }
}
