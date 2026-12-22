//! The terminals' statuses and busy flags: the busy flag the server last
//! reported, the statuses it sent, and the `MarkSeen`s due for the terminals
//! in view. Held as `impl Mirror` blocks; the state itself ([`Mirror`]'s
//! `busy` and `statuses` fields) stays in the parent.

use std::collections::HashMap;

use witty_protocol::{ClientMsg, LayoutNode, TerminalId, TerminalView};

use super::{Mirror, active_tab};

impl Mirror {
    /// Whether the server last reported a program running in `term`.
    pub(crate) fn is_busy(&self, term: TerminalId) -> bool {
        self.busy.get(&term).copied().unwrap_or(false)
    }

    /// Takes the server's report of whether a program runs in `term`.
    pub(crate) fn set_busy(&mut self, term: TerminalId, busy: bool) {
        self.busy.insert(term, busy);
    }

    /// Each terminal's status, as the server last sent it.
    pub(crate) fn statuses(&self) -> &HashMap<TerminalId, TerminalView> {
        &self.statuses.terminals
    }

    /// The `MarkSeen`s due (see [`crate::status::seen_to_send`]) for the
    /// terminals in view: the active tab's and the shown scratch terminal.
    pub(crate) fn seen_to_send(&mut self, window_focused: bool) -> Vec<ClientMsg> {
        let Some(ws) = &self.ws else {
            return Vec::new();
        };
        let visible = &mut self.statuses.visible;
        visible.clear();
        if let Some(term) = self.zoomed {
            visible.push(term);
        } else if let Some(tab) = active_tab(ws) {
            visible.extend(tab.nodes().iter().filter_map(|n| match n {
                LayoutNode::Leaf(t) => (!tab.hidden_member(*t)).then_some(*t),
                LayoutNode::Split { .. } => None,
            }));
        }
        if let Some(s) = ws.scratch.as_ref().filter(|s| s.shown) {
            visible.push(s.term);
        }
        crate::status::seen_to_send(
            window_focused,
            visible,
            &self.statuses.terminals,
            &mut self.statuses.seen_sent,
        )
    }
}

/// What tests set up directly, where no server message says it.
#[cfg(test)]
impl Mirror {
    /// Takes `v` as its terminal's status.
    pub(crate) fn insert_status(&mut self, v: TerminalView) {
        self.statuses.terminals.insert(v.id, v);
    }

    /// Forgets every busy flag.
    pub(crate) fn clear_busy(&mut self) {
        self.busy.clear();
    }
}
