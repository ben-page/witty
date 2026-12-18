//! A draft and a running operation belong to this window. Keep ordinary switches
//! quiet. Ask before losing local state or the ability to answer a Git prompt.
//! Confirmation only resumes the original action, including any server checks.

use super::{ClientApp, ClientMsg, CloseTarget, Confirmed, Dialog, TabId};
use witty_protocol::{LayoutNode, TerminalId};

impl ClientApp {
    /// Closing the last tab can also close the window holding other workspaces' drafts.
    fn tab_risks(&self, tabs: &[TabId]) -> (bool, bool) {
        let last = self
            .mirror
            .workspace()
            .is_some_and(|ws| !ws.tabs.is_empty() && ws.tabs.iter().all(|t| tabs.contains(&t.id)));
        self.git.risks((!last).then_some(tabs))
    }

    fn terminal_risks(&self, term: TerminalId) -> (bool, bool) {
        if let Some(ws) = self.mirror.workspace()
            && ws.tabs.len() == 1
            && matches!(ws.tabs[0].nodes(), [LayoutNode::Leaf(id)] if *id == term)
        {
            self.git.risks(None)
        } else {
            (false, false)
        }
    }

    fn message_risks(&self, msgs: &[ClientMsg]) -> (bool, bool) {
        match msgs {
            [ClientMsg::EndWorkspace { workspace }] => {
                if self.mirror.workspace().is_some_and(|w| w.id == *workspace) {
                    self.git.risks(None)
                } else {
                    self.git.workspace_risks(*workspace)
                }
            }
            [ClientMsg::MoveWorkspace { workspace, .. }] => self.git.workspace_risks(*workspace),
            [ClientMsg::CloseTerminal { term }] => self.terminal_risks(*term),
            [
                ClientMsg::MoveTabToWorkspace { tab, .. }
                | ClientMsg::MoveTabToNewWindow { tab }
                | ClientMsg::DropTabOutside { tab },
            ] => self.git.risks(Some(&[*tab])),
            [ClientMsg::CloseTab { .. }, ..] => {
                let tabs: Vec<_> = msgs
                    .iter()
                    .filter_map(|msg| {
                        if let ClientMsg::CloseTab { tab } = msg {
                            Some(*tab)
                        } else {
                            None
                        }
                    })
                    .collect();
                self.tab_risks(&tabs)
            }
            _ => (false, false),
        }
    }

    fn git_risks(&self, action: &Confirmed) -> (bool, bool) {
        match action {
            Confirmed::Send(msgs) => self.message_risks(msgs),
            Confirmed::CheckClose(CloseTarget::Tabs(tabs), _) => self.tab_risks(tabs),
            Confirmed::CheckClose(CloseTarget::Terminal(term), _) => self.terminal_risks(*term),
            Confirmed::QuitAll
            | Confirmed::RestartServer
            | Confirmed::Upgrade
            | Confirmed::CloseWindow
            | Confirmed::DismissWindow
            | Confirmed::Reconnect => self.git.risks(None),
        }
    }

    /// Also covers existing confirmations, including Overview and aborted upgrades.
    pub(in crate::app) fn annotate_git_warning(&self, d: &mut Dialog) {
        let Dialog::Confirm { text, then, .. } = d else {
            return;
        };
        let (dirty, running) = self.git_risks(then);
        if dirty {
            text.push_str("\n\nYou’ll lose unsent Git drafts in the affected tabs.");
        }
        if running {
            text.push_str(
                "\n\nA Git operation is in progress. It may finish on the server, but requests \
                 for input can fail. Check the result before retrying.",
            );
        }
    }

    /// Even if another dialog blocks this one, keep the original action on hold.
    pub(in crate::app) fn guard_git(
        &mut self,
        text: &str,
        ok: &'static str,
        then: Confirmed,
    ) -> bool {
        if self.git_risks(&then) == (false, false) {
            return false;
        }
        self.open_dialog(Dialog::Confirm {
            text: text.into(),
            ok,
            then,
        });
        true
    }

    /// The receiving window has no access to drafts or prompts in this one.
    pub(in crate::app) fn move_reviewed(&mut self, msg: ClientMsg) {
        if let ClientMsg::MoveWorkspace {
            workspace,
            new_window: false,
        } = &msg
            && self
                .workspace_list()
                .iter()
                .any(|ws| ws.id == *workspace && ws.owner.is_some() && ws.has_git)
        {
            // Drafts are private. The recipient can see that a Git tab exists,
            // but only its owner can tell whether the user is editing a draft.
            self.open_dialog(Dialog::Confirm {
                text: "Move this workspace here? Any unsent Git drafts in the other window will be lost. A Git operation may still need input there.".into(),
                ok: "Move",
                then: Confirmed::Send(vec![msg]),
            });
        } else if self.message_risks(std::slice::from_ref(&msg)) == (false, false) {
            self.send(msg);
        } else if matches!(msg, ClientMsg::DropTabOutside { .. }) {
            // Claims depend on recent pointer movement. After a modal response,
            // the intended destination is unknown. An explicit move keeps its target.
            self.show_notice(
                "Tab kept here to protect a Git draft or operation. Use Move to Workspace in the tab menu.",
            );
        } else {
            self.open_dialog(Dialog::Confirm {
                text: if matches!(msg, ClientMsg::MoveWorkspace { .. }) {
                    "Move this workspace?"
                } else {
                    "Move this tab?"
                }
                .into(),
                ok: "Move",
                then: Confirmed::Send(vec![msg]),
            });
        }
    }

    /// A native close request must be cancelled while the dialog is open.
    pub(in crate::app) fn guard_window_close(&mut self) -> bool {
        !self.life.detached()
            && !self.life.quitting()
            && self.guard_git("Close this window?", "Close", Confirmed::CloseWindow)
    }

    /// Detach once. The close request eframe sends back must pass through.
    pub(in crate::app) fn close_window_now(&mut self) {
        if !self.life.detached() {
            self.finish_preview_on_exit();
            self.life.mark_detached();
            self.send(ClientMsg::Detach);
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
