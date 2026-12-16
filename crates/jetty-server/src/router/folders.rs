//! The folders observed for terminals.

use jetty_core::{TerminalId, WorkspaceId};

use super::Router;
use crate::view::terminal_cwd;

impl Router {
    /// The folder the OS reports for terminal `t`.
    pub(super) fn io_cwd(&self, t: TerminalId) -> Option<String> {
        self.terminals.cwd(t)
    }

    /// The folder known for terminal `t`: reported by its shell (OSC 7),
    /// else as the OS reports it now, else as last observed.
    pub(super) fn known_cwd(&self, t: TerminalId) -> Option<String> {
        terminal_cwd(t, &self.model, &|t| self.io_cwd(t))
    }

    /// Records the folders the OS reports for `ts` (one `/proc` read each),
    /// so titles, Recently closed records and reopening have a folder even
    /// when the shell reports none. A reported folder is never replaced. A
    /// changed folder is located again.
    pub(super) fn observe_cwds(&mut self, ts: &[TerminalId]) {
        for &t in ts {
            if self.model.terminal(t).is_some_and(|i| !i.cwd.is_reported())
                && let Some(cwd) = self.io_cwd(t)
                && self.model.observe_cwd(t, cwd)
            {
                self.layouts.changed(self.now.at);
                self.locate_terminal(t);
            }
        }
    }

    /// Like [`observe_cwds`](Self::observe_cwds) for `ws`'s scratch terminal,
    /// when every tab left passes `closing`: the close or move retires the
    /// workspace, which ends its scratch terminal too.
    pub(super) fn record_scratch_cwd_if_emptied(
        &mut self,
        ws: WorkspaceId,
        closing: impl Fn(&jetty_core::Tab) -> bool,
    ) {
        let scratch = self
            .model
            .workspace(ws)
            .filter(|wk| wk.tabs.iter().all(&closing))
            .and_then(|wk| wk.scratch)
            .map(|s| s.terminal);
        if let Some(s) = scratch {
            self.observe_cwds(&[s]);
        }
    }
}
