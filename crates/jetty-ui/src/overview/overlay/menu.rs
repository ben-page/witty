//! The overlay's row menu: opening it on the selected row, the keys and
//! pointer it takes, and choosing a row action (what the menu runs and what
//! a key on a row runs). A child of `overlay`, so it reaches the state's
//! private fields without widening them.

use egui::{Key, Pos2};
use jetty_protocol::ClientMsg;

use super::OverviewState;
use crate::overview::actions::{Outcome, RowAction, outcome};
use crate::overview::dialogs::OverviewDialog;
use crate::overview::feedback::{MenuFeedback, OverviewFacts};
use crate::overview::menu_state::{MenuStep, RowMenu};
use crate::overview::overlay_types::Effect;
use crate::overview::row_types::Row;

impl OverviewState {
    /// Opens the selected row's menu (at `at` when asked with the mouse),
    /// in place of any open one; nothing when the row offers nothing.
    pub(in crate::overview) fn open_menu(&mut self, at: Option<Pos2>, facts: OverviewFacts) {
        let (Some(row), Some(view)) = (self.list.selected_row(), self.list.view()) else {
            return;
        };
        if let Some(menu) = RowMenu::new(row, view, &self.homes, facts.window_mode, at) {
            self.menu = Some(menu);
            if at.is_none() {
                // Beside the row: the list scrolls it into view first.
                self.list.show_selected();
            }
        }
    }

    /// A key while the row menu is open (see [`RowMenu::key`]).
    pub(in crate::overview) fn menu_key(&mut self, key: Key, facts: OverviewFacts) {
        if let Some(m) = &mut self.menu {
            let step = m.key(key);
            self.take_menu_step(step, facts);
        }
    }

    /// What the pointer did to the row menu the frame drew (see
    /// [`RowMenu::apply`]). Returns whether it changed anything shown.
    pub(in crate::overview) fn apply_menu(
        &mut self,
        f: MenuFeedback,
        facts: OverviewFacts,
    ) -> bool {
        // Closed earlier in the frame (the backdrop click on the preview, or
        // a click that selected another row): that change is already
        // reported.
        let Some(m) = &mut self.menu else {
            return false;
        };
        let step = m.apply(f);
        self.take_menu_step(step, facts)
    }

    /// Carries out what the row menu reported: it closes, and an entry it
    /// ran is chosen on the selected row. Returns whether it closed.
    fn take_menu_step(&mut self, step: MenuStep, facts: OverviewFacts) -> bool {
        match step {
            MenuStep::Stays => false,
            MenuStep::Closes => {
                self.menu = None;
                true
            }
            MenuStep::Runs(action) => {
                self.menu = None;
                self.choose(action, facts);
                true
            }
        }
    }

    /// Carries out `action` on the selected row. `facts.has_workspace` is false
    /// in a window that shows only the Overview.
    pub(crate) fn choose(&mut self, action: RowAction, facts: OverviewFacts) {
        let (Some(row), Some(view)) = (self.list.selected_row(), self.list.view()) else {
            return;
        };
        if let (RowAction::Restore | RowAction::Open, Row::Closed { session, .. }) = (action, row) {
            // The window's own reopen: it resolves the session's profile and
            // asks before running its last command again.
            self.dialog = Some(OverviewDialog::Reopen(*session));
            return;
        }
        for o in outcome(action, row, view, facts.has_workspace, facts.window_mode) {
            let effect = match o {
                Outcome::Send(m @ ClientMsg::MarkSeen { term }) => {
                    self.preview.send_about(term, m, &mut self.effects);
                    continue;
                }
                Outcome::Send(m) => Effect::Send(m),
                Outcome::CloseTerminal { term, question } => {
                    Effect::CloseTerminal { term, question }
                }
                Outcome::RevealWithToken(t) => Effect::Reveal(t),
                Outcome::RaiseWithToken(ws) => Effect::RaiseWorkspace(ws),
                Outcome::AttachHere(to) => Effect::AttachHere(to),
                Outcome::Launch(target) => Effect::Launch(target),
                Outcome::CloseOverlay => Effect::Close,
                Outcome::CloseWindow => Effect::CloseWindow,
                Outcome::Confirm { text, then } => {
                    self.dialog = Some(OverviewDialog::ConfirmEnd { text, then });
                    continue;
                }
                Outcome::RenameDialog(tab) => {
                    let title = view
                        .workspaces
                        .iter()
                        .flat_map(|w| &w.tabs)
                        .find(|t| t.id == tab)
                        .map_or_else(String::new, |t| t.title.to_string());
                    self.dialog = Some(OverviewDialog::Rename { tab, title });
                    continue;
                }
                Outcome::RerunDialog(session) => {
                    self.dialog = Some(OverviewDialog::Reopen(session));
                    continue;
                }
            };
            self.effects.push(effect);
        }
    }
}
