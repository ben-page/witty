//! The tray item's menu: `com.canonical.dbusmenu`, exported at `/MenuBar`.
//!
//! The host asks for the menu (`GetLayout`, `GetGroupProperties`, `GetProperty`) and reports clicks (`Event`,
//! `EventGroup`). [`MenuBar::replace`] says what a new menu changed, for the item to announce:
//!
//! - `ItemsPropertiesUpdated` for the entries in both menus whose properties changed. A host may read an entry's
//!   properties only once and again at this signal (GNOME's `AppIndicator` extension), so a changed layout alone would
//!   leave it with old text. Each entry is sent with all its properties: a host may take one left out for its default
//!   (Quickshell).
//! - `LayoutUpdated`, with a new revision, only when entries came, went or moved. Each submenu whose own entries did
//!   is named first, because a host may read again only the level a signal names (Plasma). The root comes last and
//!   every time, because a host may act on the last of several signals alone, and take its level for the whole menu
//!   (the client library of Ironbar).
//!
//! Item ids: id 0 is the root. Every other item's id, whatever its kind, is the caller's, in
//! `1..=`[`MAX_MENU_ID`] (2^30 − 1), and unique in the menu. None is generated: a host keeps the properties of
//! an item it already holds when its id comes back, so an id that named a separator and then a submenu would
//! leave the submenu drawn as a separator. A click on an action is reported with its id; a click on a submenu, a
//! separator or an unknown id reports nothing. Keeping one id to one kind over the menu's life is the caller's
//! duty; this crate only refuses a menu that gives one id two kinds at once.

use std::collections::HashSet;

use crate::introspect::{self, INTROSPECTABLE_INTERFACE};
use crate::object::error_name;
use crate::{Message, Properties, Reply, Signature, Value};

mod menu;
mod xml;

pub(crate) use menu::Menu;
use menu::{Changes, Node, Wanted, entry};
use xml::MENU_XML;

/// The menu object's path.
pub(crate) const MENU_PATH: &str = "/MenuBar";
/// The interface.
pub(crate) const DBUSMENU_INTERFACE: &str = "com.canonical.dbusmenu";
/// The root's id.
const ROOT: i32 = 0;
/// The largest id a caller's menu item (action, submenu or separator) may have.
pub const MAX_MENU_ID: u32 = (1 << 30) - 1;
/// The most items one menu may hold.
const MAX_MENU_ITEMS: usize = 1024;
/// The deepest one menu may nest (the root's items are level 1). Each level nests three D-Bus containers.
const MAX_MENU_DEPTH: usize = 8;
/// The most clicks one call reports (an `EventGroup` may list many).
const MAX_CLICKS_PER_CALL: usize = 16;
/// The dbusmenu protocol version this menu speaks.
const DBUSMENU_VERSION: u32 = 3;

/// One entry of the tray menu.
///
/// Callers build it as a literal; it is `#[non_exhaustive]` so new kinds of entry can be added.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MenuItem {
    /// An entry the user can click. A click is reported with `id`, which must be in `1..=`[`MAX_MENU_ID`] and
    /// unique in the menu (among all items, whatever their kind). A disabled entry is shown greyed out and its clicks are not reported.
    Action {
        /// The caller's id for the entry.
        id: u32,
        /// The text shown, as given (an underscore is shown as one; this crate escapes dbusmenu's mnemonic mark).
        label: String,
        /// Whether the entry can be clicked.
        enabled: bool,
        /// Whether the entry is shown. A hidden one keeps its place, and its clicks are still reported: the host
        /// may have shown it when it was clicked.
        visible: bool,
    },
    /// An entry that opens a submenu.
    Submenu {
        /// The caller's id for the entry: in `1..=`[`MAX_MENU_ID`], unique in the menu, and stable (see the
        /// module docs).
        id: u32,
        /// The text shown.
        label: String,
        /// Whether the entry is shown. A hidden one keeps its place.
        visible: bool,
        /// The submenu's entries.
        items: Vec<MenuItem>,
    },
    /// A separator line.
    Separator {
        /// The caller's id for the line: in `1..=`[`MAX_MENU_ID`], unique in the menu, and stable.
        id: u32,
    },
}

/// The ids of an `ai` argument.
fn id_list(v: &Value) -> Option<Vec<i32>> {
    let Value::Array(_, items) = v else {
        return None;
    };
    items
        .iter()
        .map(|v| match v {
            Value::I32(i) => Some(*i),
            _ => None,
        })
        .collect()
}

fn ids_value(ids: Vec<i32>) -> Value {
    Value::Array(
        Signature::fixed("i"),
        ids.into_iter().map(Value::I32).collect(),
    )
}

fn unknown_id(id: i32) -> Reply {
    Reply::Error(
        error_name::INVALID_ARGS.to_owned(),
        format!("no menu item {id}"),
    )
}

/// A signal of the menu's interface, ready to send.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MenuSignal {
    pub(crate) member: &'static str,
    pub(crate) signature: &'static str,
    pub(crate) body: Vec<Value>,
}

/// The `/MenuBar` object's state: the menu, its revision and the interface's properties.
#[derive(Debug, Clone)]
pub(crate) struct MenuBar {
    menu: Menu,
    revision: u32,
    props: Properties,
}

impl MenuBar {
    /// A menu bar at revision 1.
    pub(crate) fn new(menu: Menu) -> Self {
        let mut props = Properties::new();
        props.set(DBUSMENU_INTERFACE, "Version", Value::U32(DBUSMENU_VERSION));
        props.set(
            DBUSMENU_INTERFACE,
            "TextDirection",
            Value::Str("ltr".into()),
        );
        props.set(DBUSMENU_INTERFACE, "Status", Value::Str("normal".into()));
        props.set(
            DBUSMENU_INTERFACE,
            "IconThemePath",
            Value::Array(Signature::fixed("s"), Vec::new()),
        );
        Self {
            menu,
            revision: 1,
            props,
        }
    }

    /// Replaces the menu and returns the signals that tell the host what changed, in the order to send them (see
    /// the module docs); none for an equal menu. The revision goes up with the layout only.
    pub(crate) fn replace(&mut self, menu: Menu) -> Vec<MenuSignal> {
        let Changes { entries, parents } = menu.changes_since(&self.menu);
        self.menu = menu;
        let mut signals = Vec::new();
        if !entries.is_empty() {
            signals.push(MenuSignal {
                member: "ItemsPropertiesUpdated",
                signature: "a(ia{sv})a(ias)",
                body: vec![
                    Value::Array(Signature::fixed("(ia{sv})"), entries),
                    Value::Array(Signature::fixed("(ias)"), Vec::new()),
                ],
            });
        }
        if !parents.is_empty() {
            self.revision = self.revision.wrapping_add(1).max(1);
            let submenus = parents.into_iter().filter(|&id| id != ROOT);
            signals.extend(submenus.chain([ROOT]).map(|parent| MenuSignal {
                member: "LayoutUpdated",
                signature: "ui",
                body: vec![Value::U32(self.revision), Value::I32(parent)],
            }));
        }
        signals
    }

    /// Answers a call to `/MenuBar`; the caller ids of clicked, enabled actions are pushed to `clicks`.
    pub(crate) fn answer(&self, msg: &Message, clicks: &mut Vec<u32>) -> Reply {
        if msg.interface.as_deref() == Some(INTROSPECTABLE_INTERFACE)
            && msg.member.as_deref() == Some("Introspect")
        {
            return introspect::reply(MENU_XML);
        }
        if let Some(reply) = self.props.answer(msg) {
            return reply;
        }
        if msg
            .interface
            .as_deref()
            .is_some_and(|i| i != DBUSMENU_INTERFACE)
        {
            return Reply::unknown_method(msg);
        }
        let body = msg.body.as_slice();
        match msg.member.as_deref() {
            Some("GetLayout") => self.get_layout(body),
            Some("GetGroupProperties") => self.get_group_properties(body),
            Some("GetProperty") => self.get_property(body),
            Some("Event") => match body {
                [Value::I32(id), Value::Str(event), _, Value::U32(_)] => {
                    if self.event(*id, event, clicks, &mut 0) {
                        Reply::empty()
                    } else {
                        unknown_id(*id)
                    }
                }
                _ => Reply::invalid_args("isvu"),
            },
            Some("EventGroup") => self.event_group(body, clicks),
            Some("AboutToShow") => match body {
                [Value::I32(id)] if self.menu.node(*id).is_some() => {
                    Reply::Ok(Signature::fixed("b"), vec![Value::Bool(false)])
                }
                [Value::I32(id)] => unknown_id(*id),
                _ => Reply::invalid_args("i"),
            },
            Some("AboutToShowGroup") => match body {
                [ids] => match id_list(ids) {
                    Some(ids) => {
                        let errors = ids
                            .into_iter()
                            .filter(|id| self.menu.node(*id).is_none())
                            .collect();
                        Reply::Ok(
                            Signature::fixed("aiai"),
                            vec![ids_value(Vec::new()), ids_value(errors)],
                        )
                    }
                    None => Reply::invalid_args("ai"),
                },
                _ => Reply::invalid_args("ai"),
            },
            _ => Reply::unknown_method(msg),
        }
    }

    fn get_layout(&self, body: &[Value]) -> Reply {
        let [Value::I32(parent), Value::I32(depth), names] = body else {
            return Reply::invalid_args("iias");
        };
        let Some(wanted) = Wanted::from_names(names) else {
            return Reply::invalid_args("iias");
        };
        match self.menu.layout(*parent, *depth, wanted) {
            Some(layout) => Reply::Ok(
                Signature::fixed("u(ia{sv}av)"),
                vec![Value::U32(self.revision), layout],
            ),
            None => unknown_id(*parent),
        }
    }

    fn get_group_properties(&self, body: &[Value]) -> Reply {
        let [ids, names] = body else {
            return Reply::invalid_args("aias");
        };
        let (Some(ids), Some(wanted)) = (id_list(ids), Wanted::from_names(names)) else {
            return Reply::invalid_args("aias");
        };
        // An empty list asks for every item. Otherwise each known id is answered once, however often it is
        // listed: at most one entry per menu item.
        let nodes: Vec<&Node> = if ids.is_empty() {
            self.menu.nodes.iter().collect()
        } else {
            let mut seen = HashSet::new();
            ids.iter()
                .filter_map(|id| self.menu.node(*id))
                .filter(|node| seen.insert(node.id))
                .collect()
        };
        let entries = nodes.into_iter().map(|node| entry(node, wanted)).collect();
        Reply::Ok(
            Signature::fixed("a(ia{sv})"),
            vec![Value::Array(Signature::fixed("(ia{sv})"), entries)],
        )
    }

    fn get_property(&self, body: &[Value]) -> Reply {
        let [Value::I32(id), Value::Str(name)] = body else {
            return Reply::invalid_args("is");
        };
        let Some(node) = self.menu.node(*id) else {
            return unknown_id(*id);
        };
        match menu::properties(node, Wanted::one(name)) {
            Value::Dict(_, _, mut entries) if !entries.is_empty() => {
                let (_, value) = entries.swap_remove(0);
                Reply::Ok(Signature::fixed("v"), vec![value])
            }
            _ => Reply::Error(
                error_name::INVALID_ARGS.to_owned(),
                format!("menu item {id} has no property {name}"),
            ),
        }
    }

    /// One event; returns whether the item exists. A `clicked` on an enabled action is pushed to `clicks`,
    /// unless `clicks` already holds [`MAX_CLICKS_PER_CALL`]; then it is counted in `ignored`.
    fn event(&self, id: i32, event: &str, clicks: &mut Vec<u32>, ignored: &mut usize) -> bool {
        if self.menu.node(id).is_none() {
            return false;
        }
        if event == "clicked"
            && let Some(action) = self.menu.clicked(id)
        {
            if clicks.len() < MAX_CLICKS_PER_CALL {
                clicks.push(action);
            } else {
                *ignored += 1;
            }
        }
        true
    }

    fn event_group(&self, body: &[Value], clicks: &mut Vec<u32>) -> Reply {
        let [Value::Array(_, events)] = body else {
            return Reply::invalid_args("a(isvu)");
        };
        let mut errors = Vec::new();
        let mut ignored = 0;
        for event in events {
            let Value::Struct(fields) = event else {
                return Reply::invalid_args("a(isvu)");
            };
            let [Value::I32(id), Value::Str(kind), _, Value::U32(_)] = fields.as_slice() else {
                return Reply::invalid_args("a(isvu)");
            };
            if !self.event(*id, kind, clicks, &mut ignored) {
                errors.push(*id);
            }
        }
        if ignored > 0 {
            tracing::warn!(
                ignored,
                "a menu EventGroup listed more clicks than one call reports; ignoring the rest"
            );
        }
        Reply::Ok(Signature::fixed("ai"), vec![ids_value(errors)])
    }
}

#[cfg(test)]
mod tests;
