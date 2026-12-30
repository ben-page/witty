//! Revalidate every member of a reviewed tab before dispatching a single broadcast event.

use witty_core::{Layout, WindowId};
use witty_protocol::{BroadcastChoice, BroadcastInput, TabId, TerminalId, needs_user};

use super::Router;

type Pane = (TerminalId, BroadcastChoice);

impl Router {
    pub(in crate::router) fn broadcast_input(
        &mut self,
        window: WindowId,
        tab: TabId,
        focused: TerminalId,
        members: &[Pane],
        input: &BroadcastInput,
    ) {
        let Some(connection) = self.connections.get(window) else {
            return;
        };
        let Some(workspace) = connection
            .shows()
            .and_then(|s| self.model.workspace(s.workspace))
        else {
            return;
        };
        let Some(active) = workspace.tabs.get(workspace.active_tab) else {
            return;
        };
        let mut review = members.iter();
        if !connection.focus.focused
            || connection.subscribed()
            || active.id != tab.into()
            || active.focused() != Some(focused.into())
            || !active
                .layout()
                .is_some_and(|l| self.matches_review(active, l, &mut review))
            || review.next().is_some()
            || members
                .iter()
                .filter(|(_, choice)| *choice == BroadcastChoice::Selected)
                .count()
                < 2
        {
            return;
        }
        for &(t, choice) in members {
            if choice == BroadcastChoice::Selected {
                match input {
                    BroadcastInput::Key(event) => self.key(window, t, event),
                    BroadcastInput::Text(text) => self.text(window, t, text),
                    BroadcastInput::Paste(text) => self.paste(window, t, text),
                    BroadcastInput::PasteRaw(text) => self.paste_raw(window, t, text),
                }
            }
        }
    }

    // One match per leaf in tree order precludes duplicates, omitted panes and
    // targets in other tabs, scratch or another window. Do not allocate per key.
    fn matches_review(
        &self,
        tab: &witty_core::Tab,
        layout: &Layout,
        review: &mut std::slice::Iter<'_, Pane>,
    ) -> bool {
        match layout {
            Layout::Split { a, b, .. } => {
                self.matches_review(tab, a, review) && self.matches_review(tab, b, review)
            }
            Layout::Leaf(id) => {
                let Some(&(term, choice)) = review.next() else {
                    return false;
                };
                let Some(info) = self.model.terminal(*id) else {
                    return false;
                };
                let blocked = tab.hidden_member(*id)
                    || info.held.is_some()
                    || needs_user(
                        self.status.board().status(*id).into(),
                        self.messages.asks_in(*id),
                    );
                term == TerminalId::from(*id)
                    && !self.terminals.is_stopped(*id)
                    && blocked == (choice == BroadcastChoice::Excluded)
            }
        }
    }
}
