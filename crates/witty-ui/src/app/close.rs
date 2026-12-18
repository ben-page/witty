//! Closing a tab, a pane or an Overview row's terminal: the window asks the server to close it unless a program is
//! running in it, and the server closes it or answers `CloseAsks`, which opens the confirmation here. After an aborted
//! upgrade the window's own closes ask at once instead (`upgrade`).
//! The `git` module guards local drafts and prompts. The `tests` cover both safeguards.

mod git;

use witty_protocol::{ClientMsg, CloseTarget, TabId, TerminalId, WireVec};

use super::{ClientApp, Confirmed, Dialog};
use crate::command::CloseQuestion;

/// Shown when the server's answer finds a dialog open, so no question can be.
const NOT_CLOSED: &str = "Not closed: another dialog is open.";

/// The closes the server has not answered yet, as far as the window needs them.
#[derive(Default)]
pub(super) struct Closes {
    /// The last close sent and the question its command asks. An answer may be to an earlier one.
    last: Option<(CloseTarget, CloseQuestion)>,
    /// Answers (a `CloseAsks`' target, `own` and `scratch`) that came under an upgrade's overlay, where no dialog
    /// opens: to closes the server held meanwhile and handled before it said the upgrade aborted.
    held: Vec<(CloseTarget, bool, bool)>,
}

impl Closes {
    /// Forgets the old connection's closes.
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}

impl ClientApp {
    /// Closes the pane showing `term` (or the scratch terminal).
    pub(super) fn close_terminal(&mut self, term: TerminalId) {
        self.close_unless_running(CloseTarget::Terminal(term), CloseQuestion::Pane);
    }

    /// Closes `tab`; nothing when the workspace no longer has it.
    pub(super) fn close_tab(&mut self, tab: TabId) {
        if self.has_tab(tab) {
            self.close_unless_running(CloseTarget::Tabs([tab].into()), CloseQuestion::Tab);
        }
    }

    /// Closes every tab but `kept`; nothing when the workspace no longer has `kept`, or has only it.
    pub(super) fn close_other_tabs(&mut self, kept: TabId) {
        let Some(ws) = self.mirror.workspace().filter(|_| self.has_tab(kept)) else {
            return;
        };
        let others: Vec<TabId> = ws
            .tabs
            .iter()
            .map(|t| t.id)
            .filter(|&t| t != kept)
            .collect();
        if !others.is_empty() {
            // Never cut: the view's own list of tabs has the same cap.
            let others = CloseTarget::Tabs(WireVec::cut(others));
            self.close_unless_running(others, CloseQuestion::OtherTabs);
        }
    }

    /// Ask locally before a successful close could lose a draft or prompt.
    pub(super) fn close_unless_running(&mut self, target: CloseTarget, question: CloseQuestion) {
        let prompt = match question {
            CloseQuestion::OtherTabs => "Close the other tabs?",
            CloseQuestion::Tab => "Close this tab?",
            CloseQuestion::Pane | CloseQuestion::Overview { .. } => "Close this terminal?",
        };
        if !self.guard_git(
            prompt,
            "Close",
            Confirmed::CheckClose(target.clone(), question.clone()),
        ) {
            self.close_reviewed(target, question);
        }
    }

    /// The server still checks running programs and scratch terminals.
    pub(super) fn close_reviewed(&mut self, target: CloseTarget, question: CloseQuestion) {
        if self.try_send(ClientMsg::CloseUnlessRunning(target.clone())) {
            self.closes.last = Some((target, question));
        }
    }

    /// `CloseAsks`: the server closed nothing, because a program is running in `target` (`own`) or in the scratch
    /// terminal that would end with it (`scratch`). Asks, with the question of the command that sent the close, or a
    /// general one when another close was sent since. Confirmed, it closes whatever runs; the server skips what
    /// another window closed meanwhile. With another dialog open nothing is asked, and a notice says so.
    pub(super) fn close_asks(&mut self, target: CloseTarget, own: bool, scratch: bool) {
        if self.upgrade.holds_input() {
            self.closes.held.push((target, own, scratch));
            return;
        }
        let question = match (&self.closes.last, &target) {
            (Some((last, question)), _) if *last == target => question,
            (_, CloseTarget::Terminal(_)) => &CloseQuestion::Pane,
            (_, CloseTarget::Tabs(tabs)) if tabs.len() > 1 => &CloseQuestion::OtherTabs,
            (_, CloseTarget::Tabs(_)) => &CloseQuestion::Tab,
        };
        let text = question.text(own, scratch);
        let then = plain_closes(&target);
        // The same close sent twice (a double click): its question is open already.
        let asking = match self.dialog.as_ref() {
            Some(Dialog::Confirm {
                then: Confirmed::Send(open),
                ..
            }) => *open == then,
            _ => false,
        };
        if asking {
            return;
        }
        let opened = self.open_dialog(Dialog::Confirm {
            text,
            ok: "Close",
            then: Confirmed::Send(then),
        });
        if !opened {
            self.show_notice(NOT_CLOSED);
        }
    }

    /// The upgrade's overlay is gone and this server goes on: asks what it answered meanwhile.
    pub(super) fn ask_held_closes(&mut self) {
        for (target, own, scratch) in std::mem::take(&mut self.closes.held) {
            self.close_asks(target, own, scratch);
        }
    }
}

/// The messages that close `target` whatever runs in it.
fn plain_closes(target: &CloseTarget) -> Vec<ClientMsg> {
    match target {
        CloseTarget::Terminal(term) => vec![ClientMsg::CloseTerminal { term: *term }],
        CloseTarget::Tabs(tabs) => {
            let close = |&tab| ClientMsg::CloseTab { tab };
            tabs.iter().map(close).collect()
        }
    }
}

#[cfg(test)]
mod tests;
