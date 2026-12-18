//! Closing a tab or a terminal from a window, whichever workspace holds it: at once (`CloseTab`, `CloseTerminal`), or
//! only when no program would end (`CloseUnlessRunning`).
//!
//! # What counts as running
//!
//! Asked of each terminal in the turn that closes it ([`Router::running_now`]; the reasons are in ADR-0019):
//!
//! - A program, a nested shell or `sudo -s` in front: yes.
//! - A launched command (a profile's), also after an upgrade or a crash: yes.
//! - A program that replaced a shell with integration (`exec vim`): yes, from its first moment.
//! - An agent behind the shell (`claude &`, or stopped with Ctrl+Z): yes, within one agent tick.
//! - A shell at its prompt, with or without integration, also one that replaced another (`exec fish`): no. One whose
//!   name is no known shell's, started with `exec` from a shell with integration, counts as running.
//! - A shell running its own loop or builtin: no, it cannot be told from `exec zsh` without integration.
//! - `exec` without integration, or before this server took the terminal over: no, no mark says a command began.
//! - Any other background job: no, it cannot be told from a prompt theme's helper.
//! - A program whose process has ended, its exit not handled yet: no.
//! - A command typed but not yet read by the shell: no, nothing can know.

use witty_core::{ClosedBy, TabId, TerminalId, WindowId, Workspace};
use witty_protocol::{CloseTarget, ServerMsg};

use super::Router;

impl Router {
    /// `CloseUnlessRunning` from connection `w`: closes `target` as [`close_tab`](Self::close_tab) and
    /// [`close_terminal`](Self::close_terminal) do, or, when a program is running
    /// ([`running_now`](Self::running_now)) in any terminal that would end, closes nothing and answers `w` with
    /// `CloseAsks`. Both happen in this turn, so nothing starts in between. Unknown ids are skipped.
    pub(super) fn close_unless_running(&mut self, w: WindowId, target: CloseTarget) {
        let ends = self.closed_by(&target);
        let own = ends
            .iter()
            .flat_map(|e| &e.terminals)
            .any(|&t| self.running_now(t));
        let scratch = ends
            .iter()
            .filter_map(|e| e.scratch)
            .any(|t| self.running_now(t));
        if own || scratch {
            self.connections.send(
                w,
                ServerMsg::CloseAsks {
                    target,
                    own,
                    scratch,
                },
            );
            return;
        }
        match target {
            CloseTarget::Terminal(t) => self.close_terminal(t.into()),
            CloseTarget::Tabs(tabs) => {
                for tab in tabs {
                    self.close_tab(tab.into());
                }
            }
        }
    }

    /// What closing `target` ends, workspace by workspace: a tab may have moved since the window drew it.
    fn closed_by(&self, target: &CloseTarget) -> Vec<ClosedBy> {
        match target {
            CloseTarget::Terminal(t) => {
                let t = TerminalId::from(*t);
                let ends = self.holding(t).map(|wk| wk.closing_terminal(t));
                ends.into_iter().collect()
            }
            CloseTarget::Tabs(tabs) => {
                let tabs: Vec<TabId> = tabs.iter().copied().map(TabId::from).collect();
                let all = self.model.workspaces();
                all.map(|wk| wk.closing_tabs(&tabs)).collect()
            }
        }
    }

    /// Closes `tab` and its terminals, whatever runs in them. Unknown: nothing.
    pub(super) fn close_tab(&mut self, tab: TabId) {
        let Some(wk) = self
            .model
            .workspace_of_tab(tab)
            .and_then(|ws| self.model.workspace(ws))
        else {
            return;
        };
        let (ws, ends) = (wk.id, wk.closing_tabs(&[tab]));
        self.note_folders(&ends);
        let fx = self.model.close_tab(ws, tab, self.now.unix);
        self.apply(fx);
    }

    /// Closes terminal `t`, whatever runs in it. One the router does not hold: nothing.
    pub(super) fn close_terminal(&mut self, t: TerminalId) {
        let Some(wk) = self.holding(t) else {
            return;
        };
        let ends = wk.closing_terminal(t);
        self.note_folders(&ends);
        let fx = self.model.close_terminal(t, self.now.unix);
        self.apply(fx);
    }

    /// The workspace of terminal `t`; `None` when the router does not hold it.
    fn holding(&self, t: TerminalId) -> Option<&Workspace> {
        let ws = self.model.workspace_of(t)?;
        self.model
            .workspace(ws)
            .filter(|_| self.terminals.contains(t) || self.starts.waiting(t))
    }

    /// Looks up the folders of the terminals about to end, for Recently closed.
    fn note_folders(&mut self, ends: &ClosedBy) {
        self.observe_cwds(&ends.terminals);
        self.observe_cwds(ends.scratch.as_slice());
    }
}

#[cfg(test)]
mod tests;
