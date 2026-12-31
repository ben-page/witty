//! The activity panels: each terminal's panel model, whether its panel is
//! open in this window and on which page. Held as `impl Mirror` blocks; the state itself
//! ([`Mirror`]'s `activity` field) stays in the parent.

use std::collections::HashMap;

use witty_config::{AGENT_PANELS, ActivityPanelSettings, AgentPanel};
use witty_protocol::{MessagesStateView, MessagesView, TerminalId};

use super::{KeptPage, Mirror};
use crate::activity::{ActivityPanel, commands, messages};
use crate::messages::PanelPage;

impl Mirror {
    /// Resolve the detected adapter for this pane, independent of focus.
    pub(crate) fn agent_panel(&self, term: TerminalId) -> Option<&'static AgentPanel> {
        let agent = self.statuses.terminals.get(&term)?.agent.as_ref()?;
        AGENT_PANELS
            .iter()
            .find(|p| p.adapter == agent.adapter.as_str())
    }

    fn panel_preference(&self, term: TerminalId, settings: &ActivityPanelSettings) -> bool {
        self.agent_panel(term)
            .map_or(settings.open_for_agents, |p| p.is_open(settings))
    }

    /// Whether `term`'s activity panel is open in this window.
    pub(crate) fn activity_panel_open(
        &self,
        term: TerminalId,
        settings: &ActivityPanelSettings,
    ) -> bool {
        self.activity.open.is_open(
            term,
            &self.statuses.terminals,
            &self.activity.panels,
            self.panel_preference(term, settings),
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
    /// new preference for the caller to set and save. The scratch
    /// terminal has no panel: nothing changes.
    pub(crate) fn toggle_activity_panel(
        &mut self,
        term: TerminalId,
        settings: &ActivityPanelSettings,
    ) -> Option<bool> {
        let scratch = self.ws.as_ref().and_then(|w| w.scratch.as_ref());
        if scratch.is_some_and(|s| s.term == term) {
            return None;
        }
        let chosen = self.activity.open.toggle(
            term,
            &self.statuses.terminals,
            &self.activity.panels,
            self.panel_preference(term, settings),
        );
        self.invalidate_layout();
        chosen
    }

    /// The messages of the agent in `term`; `None` for a shell, and while messages are off for the agent's kind.
    pub(crate) fn agent_messages(&self, term: TerminalId) -> Option<&MessagesView> {
        let agent = self.statuses.terminals.get(&term)?.agent.as_ref()?;
        Some(&agent.messages).filter(|m| m.state != MessagesStateView::Off)
    }

    /// The page `term`'s panel shows: the kept one, or else the commands, unless its agent has messages and none. An
    /// agent without messages, and a shell, have only the commands.
    pub(crate) fn panel_page(&self, term: TerminalId) -> PanelPage {
        if self.agent_messages(term).is_none() {
            return PanelPage::Commands;
        }
        if let Some(kept) = self.activity.pages.get(&term) {
            return kept.page;
        }
        let no_commands = commands(term, &self.activity.panels) == 0;
        if no_commands && messages(term, &self.statuses.terminals) > 0 {
            PanelPage::Messages
        } else {
            PanelPage::Commands
        }
    }

    /// Keeps `page`, which the user picked, for `term`.
    pub(crate) fn pick_panel_page(&mut self, term: TerminalId, page: PanelPage) {
        self.activity
            .pages
            .insert(term, KeptPage { page, picked: true });
    }

    /// Forgets the page of each closed panel, unless the user picked it: it is worked out anew when the panel opens
    /// again.
    pub(super) fn forget_closed_pages(&mut self, settings: &ActivityPanelSettings) {
        let mut pages = std::mem::take(&mut self.activity.pages);
        pages.retain(|&term, p| p.picked || self.activity_panel_open(term, settings));
        self.activity.pages = pages;
    }

    /// Keeps the page `term`'s panel shows while it stays open, so a command or a message that arrives switches none.
    pub(crate) fn keep_shown_page(&mut self, term: TerminalId) {
        if self.agent_messages(term).is_some() {
            let page = self.panel_page(term);
            let picked = false;
            let kept = self.activity.pages.entry(term);
            kept.or_insert(KeptPage { page, picked });
        }
    }
}
