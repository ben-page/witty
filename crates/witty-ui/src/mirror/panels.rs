//! The activity panels: each terminal's panel model and whether its panel is
//! open in this window. Held as `impl Mirror` blocks; the state itself
//! ([`Mirror`]'s `activity` field) stays in the parent.

use std::collections::HashMap;

use witty_protocol::TerminalId;

use super::Mirror;
use crate::activity::ActivityPanel;

impl Mirror {
    /// Whether `term`'s activity panel is open in this window
    /// (`open_for_agents`: the setting for agent terminals).
    pub(crate) fn activity_panel_open(&self, term: TerminalId, open_for_agents: bool) -> bool {
        self.activity.open.is_open(
            term,
            &self.statuses.terminals,
            &self.activity.panels,
            open_for_agents,
        )
    }

    pub(crate) fn apply_layout_panels(&mut self, choices: &[(TerminalId, bool)]) {
        for &(term, open) in choices {
            if self.in_workspace(term) {
                self.activity.open.set_layout_open(term, open);
            }
        }
        self.invalidate_layout();
    }

    /// Every terminal's activity panel model.
    pub(crate) fn activity_panels(&self) -> &HashMap<TerminalId, ActivityPanel> {
        &self.activity.panels
    }

    /// `term`'s activity panel model, to change in place.
    pub(crate) fn activity_panel_mut(&mut self, term: TerminalId) -> Option<&mut ActivityPanel> {
        self.activity.panels.get_mut(&term)
    }

    /// `term`'s activity panel model, created by its first message.
    pub(crate) fn activity_panel_entry(&mut self, term: TerminalId) -> &mut ActivityPanel {
        self.activity
            .panels
            .entry(term)
            .or_insert_with(|| ActivityPanel::new(term))
    }

    /// Opens or closes `term`'s activity panel and lays the panes out again
    /// (see [`crate::activity::PanelOpen::toggle`]): for a terminal with an agent, returns the
    /// new `open_for_agents` for the caller to set and save. The scratch
    /// terminal has no panel: nothing changes.
    pub(crate) fn toggle_activity_panel(
        &mut self,
        term: TerminalId,
        open_for_agents: bool,
    ) -> Option<bool> {
        let scratch = self.ws.as_ref().and_then(|w| w.scratch.as_ref());
        if scratch.is_some_and(|s| s.term == term) {
            return None;
        }
        let chosen = self.activity.open.toggle(
            term,
            &self.statuses.terminals,
            &self.activity.panels,
            open_for_agents,
        );
        self.invalidate_layout();
        chosen
    }
}
