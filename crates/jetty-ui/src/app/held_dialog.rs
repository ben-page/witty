//! The held-command dialog's builder (ADR-0034).

use std::collections::HashSet;

use jetty_protocol::{LayoutNode, TerminalId, WorkspaceView};

use super::Dialog;
use crate::paste_check::visible_controls;

/// The re-run dialog for the next restored terminal of the active tab of `ws` that holds a command, is not `busy`
/// (running a program) and that this window has not asked about (`asked`): the `focused` terminal first, then the
/// tab's reading order. `None` when there is none.
pub(super) fn held_dialog(
    ws: &WorkspaceView,
    focused: Option<TerminalId>,
    asked: &HashSet<TerminalId>,
    busy: &dyn Fn(TerminalId) -> bool,
) -> Option<Dialog> {
    let tab = ws.tabs.get(usize::try_from(ws.active_tab).ok()?)?;
    let mut order: Vec<TerminalId> = tab
        .layout
        .nodes
        .iter()
        .filter_map(|n| match n {
            LayoutNode::Leaf(t) => Some(*t),
            LayoutNode::Split { .. } => None,
        })
        .collect();
    if let Some(f) = focused.filter(|f| order.contains(f)) {
        order.retain(|t| *t != f);
        order.insert(0, f);
    }
    order
        .into_iter()
        .filter(|t| !asked.contains(t) && !busy(*t))
        .find_map(|t| {
            let command = ws
                .terminals
                .iter()
                .find(|v| v.id == t)?
                .held_command
                .as_deref()
                .filter(|c| !c.is_empty())?;
            Some(Dialog::Held {
                term: t,
                command: visible_controls(command),
                label: format!(
                    "Run this again in “{}”? It was running when Jetty last stopped:",
                    tab.title
                ),
            })
        })
}
