//! The terminals the keeper holds for an older build's server (ADR-0037, "Nothing runs unseen"): no window of this
//! build can show them, so the Overview lists them, with each program's command line, and a window may end one.
//!
//! The list is the keeper's: it is asked whenever a window starts receiving the Overview (`want_fresh_overview`)
//! and again after each end, and its answer comes back as [`RouterMsg::OlderTerminals`](super::RouterMsg). The
//! router keeps the latest answer and names a terminal to end by what the keeper said, never by what a window sent:
//! a pid the list does not hold ends nothing.

use super::Router;
use crate::OlderTerminal;

impl Router {
    /// Asks the keeper for the terminals it holds for another server; its answer comes later.
    pub(super) fn ask_older_terminals(&self) {
        self.terminals.keeper().list_older();
    }

    /// The keeper's answer: the Overview lists `older` from now on, and is published if that changed.
    pub(super) fn older_terminals(&mut self, older: Vec<OlderTerminal>) {
        if self.older != older {
            self.older = older;
            self.overview.mark_stale();
        }
    }

    /// The older terminals the Overview lists.
    pub(super) fn older(&self) -> &[OlderTerminal] {
        &self.older
    }

    /// A window asks to end the older terminal whose program is `pid`: the keeper is asked to end it and to list
    /// again, and it leaves the Overview at once. A pid not listed changes nothing.
    pub(super) fn end_older_terminal(&mut self, pid: u32) {
        let Some(at) = self.older.iter().position(|t| t.pid == pid) else {
            tracing::debug!(pid, "end of an older terminal not listed");
            return;
        };
        let ended = self.older.remove(at);
        tracing::info!(
            server = ended.server,
            terminal = ended.terminal.get(),
            pid,
            "ending an older build's terminal"
        );
        let keeper = self.terminals.keeper();
        keeper.end_older(ended.server, ended.terminal);
        keeper.list_older();
        self.overview.mark_stale();
    }
}

#[cfg(test)]
mod tests;
