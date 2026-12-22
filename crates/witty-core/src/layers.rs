//! Tab-local stacks and floats. Every terminal keeps its canonical split position for docking.
use crate::{Layout, Tab, TabContent, TerminalId};

/// One special presentation. Missing entries are ordinary tiled panes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneLayer {
    /// Members of one group share the first member's split slot.
    Stack {
        /// A label local to the tab.
        group: u16,
        /// Whether this member is visible.
        active: bool,
    },
    /// Floating above the tab's tiles.
    Float {
        /// Keep above unpinned floats.
        pinned: bool,
        /// Raising a pane brings it to the front of its layer.
        order: u16,
    },
}

/// A pane menu operation, always scoped to the owning window's active tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneAction {
    /// Stack the chosen terminal with another in this tab.
    StackWith(TerminalId),
    /// Float a pane over its tab.
    Float,
    /// Toggle a floating pane's pin.
    Pin,
    /// Return to the canonical split slot.
    Dock,
}

impl Tab {
    /// The layer of a member of this tab.
    #[must_use]
    pub fn layer(&self, term: TerminalId) -> Option<PaneLayer> {
        self.layers
            .iter()
            .find(|(t, _)| *t == term)
            .map(|(_, layer)| *layer)
    }

    /// A hidden stack member must never be marked seen or receive a broadcast.
    #[must_use]
    pub fn hidden_member(&self, term: TerminalId) -> bool {
        matches!(
            self.layer(term),
            Some(PaneLayer::Stack { active: false, .. })
        )
    }

    pub(crate) fn configure_pane(&mut self, term: TerminalId, action: PaneAction) -> bool {
        let order = self.terminals();
        if !order.contains(&term) {
            return false;
        }
        match action {
            PaneAction::StackWith(peer) => {
                if peer == term
                    || !order.contains(&peer)
                    || matches!(self.layer(peer), Some(PaneLayer::Float { .. }))
                {
                    return false;
                }
                let group = if let Some(PaneLayer::Stack { group, .. }) = self.layer(peer) {
                    group
                } else {
                    let Some(group) = (0..=u16::MAX).find(|g| {
                        !self
                            .layers
                            .iter()
                            .any(|(_, l)| matches!(l,PaneLayer::Stack{group,..} if group==g))
                    }) else {
                        return false;
                    };
                    self.layers.push((
                        peer,
                        PaneLayer::Stack {
                            group,
                            active: false,
                        },
                    ));
                    group
                };
                self.layers.retain(|(t, _)| *t != term);
                self.layers.push((
                    term,
                    PaneLayer::Stack {
                        group,
                        active: true,
                    },
                ));
            }
            PaneAction::Float => {
                if matches!(self.layer(term), Some(PaneLayer::Float { .. }))
                    || !order.iter().any(|&id| {
                        id != term && !matches!(self.layer(id), Some(PaneLayer::Float { .. }))
                    })
                {
                    return false;
                }
                self.layers.retain(|(t, _)| *t != term);
                self.layers.push((
                    term,
                    PaneLayer::Float {
                        pinned: false,
                        order: 0,
                    },
                ));
            }
            PaneAction::Pin => {
                let Some(PaneLayer::Float { pinned, .. }) = self.layer(term) else {
                    return false;
                };
                self.layers.retain(|(t, _)| *t != term);
                self.layers.push((
                    term,
                    PaneLayer::Float {
                        pinned: !pinned,
                        order: 0,
                    },
                ));
            }
            PaneAction::Dock => {
                if self.layer(term).is_none() {
                    return false;
                }
                self.layers.retain(|(t, _)| *t != term);
            }
        }
        if let TabContent::Terminals { focused, .. } = &mut self.content {
            *focused = term;
        }
        self.normalize_layers();
        true
    }

    pub(crate) fn raise_member(&mut self, term: TerminalId) {
        match self.layer(term) {
            Some(PaneLayer::Stack { group, .. }) => {
                for (id, layer) in &mut self.layers {
                    if let PaneLayer::Stack { group: g, active } = layer
                        && *g == group
                    {
                        *active = *id == term;
                    }
                }
            }
            Some(PaneLayer::Float { .. }) => {
                self.layers.sort_by_key(|(t, l)| match l {
                    PaneLayer::Float { pinned, order } => (*pinned, *t == term, *order),
                    PaneLayer::Stack { .. } => (false, false, 0),
                });
                for (index, (_, l)) in self.layers.iter_mut().enumerate() {
                    if let PaneLayer::Float { order, .. } = l {
                        *order = u16::try_from(index).unwrap_or(u16::MAX);
                    }
                }
            }
            None => {}
        }
    }

    /// Drop departed members, dissolve singletons and keep one active entry
    /// per stack. A corrupt or all-floating arrangement falls back to tiles.
    pub(crate) fn normalize_layers(&mut self) {
        use std::collections::{BTreeMap, BTreeSet};
        if self.layers.is_empty() {
            return;
        }
        let order = self.terminals();
        let mut live: BTreeSet<_> = order.iter().copied().collect();
        let mut groups = BTreeMap::new();
        self.layers.retain(|(id, _)| live.remove(id));
        for &(id, l) in &self.layers {
            if let PaneLayer::Stack { group, active } = l {
                let (count, chosen) = groups.entry(group).or_insert((0, id));
                *count += 1;
                if active {
                    *chosen = id;
                }
            }
        }
        if groups.is_empty() && live.is_empty() {
            self.layers.clear();
            return;
        }
        self.layers.retain_mut(|(id, layer)| {
            if let PaneLayer::Stack { group, active } = layer {
                let (count, chosen) = groups[group];
                *active = chosen == *id;
                count > 1
            } else {
                true
            }
        });
        if let Some(term) = self.focused() {
            self.raise_member(term);
        }
    }
}

/// Project a canonical split tree onto its visible tiles. Stack membership
/// changes only the active terminal at the representative's original slot.
#[must_use]
pub fn visible_tiles(layout: &Layout, layers: &[(TerminalId, PaneLayer)]) -> Option<Layout> {
    use std::collections::BTreeSet;
    let mut result = layout.clone();
    let mut groups = BTreeSet::new();
    for id in layout.terminals() {
        let Some(&(_, layer)) = layers.iter().find(|(t, _)| *t == id) else {
            continue;
        };
        if let PaneLayer::Stack { group, .. } = layer
            && groups.insert(group)
        {
            continue;
        }
        if result.remove(id) == crate::Removal::WasLast {
            return None;
        }
    }
    replace_members(&mut result, layers);
    Some(result)
}

fn replace_members(tree: &mut Layout, layers: &[(TerminalId, PaneLayer)]) {
    match tree {
        Layout::Split { a, b, .. } => {
            replace_members(a, layers);
            replace_members(b, layers);
        }
        Layout::Leaf(id) => {
            if let Some((_, PaneLayer::Stack { group, .. })) = layers.iter().find(|(t, _)| t == id)
                && let Some((active, _)) = layers
                    .iter()
                    .find(|(_, l)| matches!(l,PaneLayer::Stack{group:g,active:true} if g==group))
            {
                *id = *active;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::lifecycle::test_support::{first_terminal, spawned, w};
    use crate::{Model, PaneAction, PaneLayer, SplitDir, UnixSeconds};
    #[test]
    fn layers_keep_one_member_active_raise_on_focus_and_restore_the_original_slots() {
        let mut model = Model::new(vec![]);
        let (ws, _) = model.attach_window(w(1)).unwrap();
        let tab = model.workspace(ws).unwrap().tabs[0].id;
        let a = first_terminal(&model, ws);
        let b = spawned(&model.split(ws, a, SplitDir::Right, None))[0];
        let c = spawned(&model.split(ws, a, SplitDir::Down, None))[0];
        let original = model.workspace(ws).unwrap().tabs[0].layout().cloned();
        let scratch = spawned(&model.toggle_scratch(ws, None))[0];
        assert_eq!(model.arrange_pane(ws, tab, scratch, PaneAction::Float), []);
        assert_eq!(
            model.arrange_pane(ws, tab, a, PaneAction::StackWith(scratch)),
            []
        );
        model.arrange_pane(ws, tab, a, PaneAction::StackWith(c));
        let active = &model.workspace(ws).unwrap().tabs[0];
        assert!(active.hidden_member(c));
        assert!(!active.hidden_member(a));
        model.focus(ws, c);
        assert!(model.workspace(ws).unwrap().tabs[0].hidden_member(a));
        model.arrange_pane(ws, tab, b, PaneAction::Float);
        model.arrange_pane(ws, tab, b, PaneAction::Pin);
        assert!(matches!(
            model.workspace(ws).unwrap().tabs[0].layer(b),
            Some(PaneLayer::Float { pinned: true, .. })
        ));
        let saved = model.saved_layout();
        let mut restored = Model::new(vec![]);
        restored.restore(saved, &[a, b, c, scratch], &|_, _| None, UnixSeconds(4));
        let rt = &restored.workspace(ws).unwrap().tabs[0];
        assert_eq!(rt.layers, model.workspace(ws).unwrap().tabs[0].layers);
        restored.attach_window_to(w(2), ws).unwrap();
        restored.arrange_pane(ws, tab, b, PaneAction::Dock);
        restored.arrange_pane(ws, tab, a, PaneAction::Dock);
        let after = &restored.workspace(ws).unwrap().tabs[0];
        assert_eq!(after.layout(), original.as_ref());
        assert_eq!(after.layers, []);
        model.close_terminal(c, UnixSeconds(6));
        let after = &model.workspace(ws).unwrap().tabs[0];
        assert!(!after.hidden_member(a));
        assert_eq!(after.layers.len(), 1);
        model.promote_pane(ws, b);
        assert!(
            model
                .workspace(ws)
                .unwrap()
                .tabs
                .iter()
                .all(|t| t.layers.is_empty())
        );
    }
}
