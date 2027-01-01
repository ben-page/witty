//! The validated menu: its nodes, ids, layout and item properties.

use std::collections::{HashMap, HashSet};
use std::mem::{Discriminant, discriminant};

use super::{MAX_MENU_DEPTH, MAX_MENU_ID, MAX_MENU_ITEMS, MenuItem};
use crate::wire::fits_in_a_reply;
use crate::{DbusError, Signature, Value};

/// What a node of the built menu is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Root,
    Action {
        label: String,
        enabled: bool,
        visible: bool,
        id: u32,
    },
    Submenu {
        label: String,
        visible: bool,
    },
    Separator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Node {
    pub(super) id: i32,
    kind: Kind,
    /// Indices into `Menu::nodes`.
    children: Vec<usize>,
}

/// A validated menu with its dbusmenu ids: `nodes[0]` is the root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Menu {
    pub(super) nodes: Vec<Node>,
    /// dbusmenu id → index into `nodes`.
    index: HashMap<i32, usize>,
}

/// What one menu changed since another.
#[derive(Debug, Default)]
pub(super) struct Changes {
    /// The `(ia{sv})` of each item in both menus whose properties differ: its id and all its properties.
    pub(super) entries: Vec<Value>,
    /// The ids of the items in both menus whose own items came, went, moved or became another sort of entry.
    pub(super) parents: Vec<i32>,
}

impl Menu {
    /// Validates `items`.
    ///
    /// # Errors
    /// [`DbusError::InvalidValue`] for an item id of 0 (the root's) or above [`MAX_MENU_ID`], two items
    /// (of any kind) with one id, more than 1024 items, nesting deeper than 8 levels, or labels so long the menu's layout
    /// (`GetLayout`, the largest reply) would not fit in one message.
    pub(crate) fn build(items: &[MenuItem]) -> Result<Self, DbusError> {
        let mut menu = Self {
            nodes: vec![Node {
                id: 0,
                kind: Kind::Root,
                children: Vec::new(),
            }],
            index: HashMap::from([(0, 0)]),
        };
        let mut seen = HashSet::new();
        menu.add(items, 0, 1, &mut seen)?;
        let layout = menu
            .layout(0, -1, Wanted::ALL)
            .map(|layout| vec![Value::U32(0), layout]);
        match layout {
            Some(body) if fits_in_a_reply(&body, &Signature::fixed("u(ia{sv}av)")) => Ok(menu),
            _ => Err(DbusError::InvalidValue(
                "a menu whose layout would not fit in one message",
            )),
        }
    }

    /// Adds `items` as the children of node `parent`, at nesting level `level`.
    fn add(
        &mut self,
        items: &[MenuItem],
        parent: usize,
        level: usize,
        seen: &mut HashSet<u32>,
    ) -> Result<(), DbusError> {
        if level > MAX_MENU_DEPTH {
            return Err(DbusError::InvalidValue(
                "a menu nested deeper than 8 levels",
            ));
        }
        for item in items {
            if self.nodes.len() > MAX_MENU_ITEMS {
                return Err(DbusError::InvalidValue("a menu of more than 1024 items"));
            }
            let (caller_id, kind) = match item {
                MenuItem::Action {
                    id,
                    label,
                    enabled,
                    visible,
                } => (
                    *id,
                    Kind::Action {
                        label: label.clone(),
                        enabled: *enabled,
                        visible: *visible,
                        id: *id,
                    },
                ),
                MenuItem::Submenu {
                    id, label, visible, ..
                } => (
                    *id,
                    Kind::Submenu {
                        label: label.clone(),
                        visible: *visible,
                    },
                ),
                MenuItem::Separator { id } => (*id, Kind::Separator),
            };
            if caller_id == 0 {
                return Err(DbusError::InvalidValue(
                    "menu item id 0 is the root's: item ids start at 1",
                ));
            }
            let Some(id) = i32::try_from(caller_id)
                .ok()
                .filter(|_| caller_id <= MAX_MENU_ID)
            else {
                return Err(DbusError::InvalidValue(
                    "a menu item id above MAX_MENU_ID (2^30 - 1)",
                ));
            };
            if !seen.insert(caller_id) {
                return Err(DbusError::InvalidValue("two menu items share an id"));
            }
            let at = self.nodes.len();
            self.nodes.push(Node {
                id,
                kind,
                children: Vec::new(),
            });
            self.index.insert(id, at);
            if let Some(node) = self.nodes.get_mut(parent) {
                node.children.push(at);
            }
            if let MenuItem::Submenu { items, .. } = item {
                self.add(items, at, level + 1, seen)?;
            }
        }
        Ok(())
    }

    pub(super) fn node(&self, id: i32) -> Option<&Node> {
        self.nodes.get(*self.index.get(&id)?)
    }

    /// The layout `(ia{sv}av)` of item `id` and its descendants down to `depth` levels (`-1`: all).
    pub(super) fn layout(&self, id: i32, depth: i32, wanted: Wanted) -> Option<Value> {
        let node = self.node(id)?;
        let children = if depth == 0 {
            Vec::new()
        } else {
            let below = if depth < 0 { depth } else { depth - 1 };
            node.children
                .iter()
                .filter_map(|&at| self.nodes.get(at))
                .filter_map(|child| self.layout(child.id, below, wanted))
                .map(|child| Value::Variant(Box::new(child)))
                .collect()
        };
        Some(Value::Struct(vec![
            Value::I32(node.id),
            properties(node, wanted),
            Value::Array(Signature::fixed("v"), children),
        ]))
    }

    /// What this menu changed since `old`, by item id.
    pub(super) fn changes_since(&self, old: &Self) -> Changes {
        let mut changes = Changes::default();
        for node in &self.nodes {
            let Some(before) = old.node(node.id) else {
                continue;
            };
            if node.kind != before.kind {
                changes.entries.push(entry(node, Wanted::ALL));
            }
            if !self.children(node).eq(old.children(before)) {
                changes.parents.push(node.id);
            }
        }
        changes
    }

    /// The ids of `node`'s items in order, each with what sort of entry it is.
    fn children(&self, node: &Node) -> impl Iterator<Item = (i32, Discriminant<Kind>)> {
        node.children
            .iter()
            .filter_map(|&at| self.nodes.get(at))
            .map(|child| (child.id, discriminant(&child.kind)))
    }

    /// The caller's id of item `id` when it is an enabled action, hidden or not.
    pub(super) fn clicked(&self, id: i32) -> Option<u32> {
        match self.node(id)?.kind {
            Kind::Action {
                id, enabled: true, ..
            } => Some(id),
            _ => None,
        }
    }
}

/// A label as dbusmenu shows it as given: `_` marks a mnemonic there, so a literal one is doubled.
fn escape_label(label: &str) -> String {
    label.replace('_', "__")
}

/// The item property names this menu serves.
const ITEM_PROPERTIES: [&str; 5] = ["label", "enabled", "visible", "children-display", "type"];

/// Which item properties a call asks for (bit `i`: `ITEM_PROPERTIES[i]`). It is made once per call from the
/// call's `propertyNames`, so filtering costs one pass over the names however long the list and however many
/// items it is applied to; duplicate and unknown names change nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Wanted(u8);

impl Wanted {
    /// Every property (an empty `propertyNames`).
    pub(super) const ALL: Self = Self(u8::MAX);

    /// From a `propertyNames` argument (`as`); `None` when it is not one.
    pub(super) fn from_names(v: &Value) -> Option<Self> {
        let Value::Array(_, names) = v else {
            return None;
        };
        if names.is_empty() {
            return Some(Self::ALL);
        }
        let mut bits = 0;
        for name in names {
            let Value::Str(name) = name else {
                return None;
            };
            bits |= Self::bit(name);
        }
        Some(Self(bits))
    }

    /// Only the property `name`.
    pub(super) fn one(name: &str) -> Self {
        Self(Self::bit(name))
    }

    fn bit(name: &str) -> u8 {
        ITEM_PROPERTIES
            .iter()
            .position(|p| *p == name)
            .map_or(0, |i| 1 << i)
    }

    fn has(self, name: &str) -> bool {
        self.0 & Self::bit(name) != 0
    }
}

/// Item `node` as an `(ia{sv})`: its id and its properties that `wanted` asks for.
pub(super) fn entry(node: &Node, wanted: Wanted) -> Value {
    Value::Struct(vec![Value::I32(node.id), properties(node, wanted)])
}

/// Item `node`'s properties that `wanted` asks for.
pub(super) fn properties(node: &Node, wanted: Wanted) -> Value {
    let all: Vec<(&str, Value)> = match &node.kind {
        Kind::Root => vec![("children-display", Value::Str("submenu".into()))],
        // `visible` is given when it is true too: Plasma keeps the last value of a property that is left out.
        Kind::Action {
            label,
            enabled,
            visible,
            ..
        } => vec![
            ("label", Value::Str(escape_label(label))),
            ("enabled", Value::Bool(*enabled)),
            ("visible", Value::Bool(*visible)),
        ],
        Kind::Submenu { label, visible } => vec![
            ("label", Value::Str(escape_label(label))),
            ("visible", Value::Bool(*visible)),
            ("children-display", Value::Str("submenu".into())),
        ],
        Kind::Separator => vec![("type", Value::Str("separator".into()))],
    };
    Value::Dict(
        Signature::fixed("s"),
        Signature::fixed("v"),
        all.into_iter()
            .filter(|(name, _)| wanted.has(name))
            .map(|(name, v)| (Value::Str(name.to_owned()), Value::Variant(Box::new(v))))
            .collect(),
    )
}
