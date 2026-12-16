//! Closing a tab or a terminal from a window, whichever workspace holds it: at once (`CloseTab`, `CloseTerminal`), or
//! only when no program would end (`CloseUnlessRunning`).

use jetty_core::{ClosedBy, TabId, TerminalId, WindowId, Workspace};
use jetty_protocol::{CloseTarget, ServerMsg};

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
            .filter(|_| self.terminals.contains(t))
    }

    /// Looks up the folders of the terminals about to end, for Recently closed.
    fn note_folders(&mut self, ends: &ClosedBy) {
        self.observe_cwds(&ends.terminals);
        self.observe_cwds(ends.scratch.as_slice());
    }
}

#[cfg(test)]
mod tests;
