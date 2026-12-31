//! Status per terminal: the router's glue to `witty_core::StatusEngine`.
//!
//! Every live terminal, attached or not, has an engine on the
//! [`StatusBoard`]. Signals reach it from four places: terminal events
//! (program reports, bells, notifications), command marks
//! (`Router::on_command_event`), client commands (input, paste, `MarkSeen`)
//! and the poll, which samples each terminal's output counter and
//! foreground process. Clear all (`MarkAllSeen`) samples the output
//! counters too, before it marks them seen. A change refreshes the
//! workspace showing the terminal only when a status it shows actually
//! changed (a change caused by terminal output is paced: see `paced_refresh`).
//!
//! The board, the clock it counts from and the poll's schedule are the
//! [`StatusTracker`]'s (`tracker`); the board's engines are in `board`. What
//! is here reads the terminals and the model and sends what changed.

use std::collections::BTreeMap;
use std::time::Instant;

use witty_core::{
    Attention, ProgramFact, StatusInput, TerminalId, TerminalNotification, WindowId, WorkspaceId,
};
use witty_protocol::{ServerMsg, needs_user};
use witty_term::ports::TerminalIo;

use super::Router;
use super::view_pace::ViewCause;
use crate::view::status_parts;
use witty_protocol::convert::notification_view;

mod board;
#[cfg(test)]
pub(super) mod running_tests;
#[cfg(test)]
mod tests;
mod tracker;

pub(crate) use board::StatusBoard;
pub(super) use tracker::StatusTracker;

impl Router {
    /// Terminal `t` is starting: its output is counted and it gets a status.
    pub(super) fn track_status(&mut self, t: TerminalId) {
        self.terminals.count_output(t);
        self.status.register(t, self.now.at);
    }

    /// Terminal `t` is gone (or never started): its status goes with it.
    pub(super) fn untrack_status(&mut self, t: TerminalId) {
        self.terminals.uncount_output(t);
        self.status.forget(t);
        self.programs.forget(t);
    }

    /// How many live terminals need the user (`witty_protocol::needs_user`) and are not muted (as
    /// `witty-tray` counts the Overview's). Counts across every
    /// workspace, so moving a terminal between workspaces does not change it.
    pub(super) fn needs_you_count(&self) -> u32 {
        u32::try_from(self.needing_you().count()).unwrap_or(u32::MAX)
    }

    /// The live terminals that need the user and are not muted.
    fn needing_you(&self) -> impl Iterator<Item = TerminalId> + '_ {
        self.status
            .board()
            .statuses()
            .filter(|(t, status)| needs_user((*status).into(), self.asks_user(*t)))
            .map(|(t, _)| t)
            .filter(|t| {
                self.model
                    .terminal(*t)
                    .is_some_and(|i| i.attention != Attention::Muted)
            })
    }

    /// [`needs_you_count`](Self::needs_you_count) by workspace, a scratch terminal under its own;
    /// a workspace with none is left out. Nothing is allocated while no terminal needs the user.
    pub(super) fn needs_you_by_workspace(&self) -> BTreeMap<WorkspaceId, u32> {
        let mut counts = BTreeMap::new();
        for ws in self
            .needing_you()
            .filter_map(|t| self.model.workspace_of(t))
        {
            *counts.entry(ws).or_default() += 1;
        }
        counts
    }

    /// Gives every window the needs-you count when it differs from the one
    /// last sent, and the workspace list when a workspace's count does. The list is
    /// built only then: this runs after every turn with output.
    pub(super) fn publish_needs_you(&mut self) {
        let count = self.needs_you_count();
        self.connections.publish_needs_you(count);
        if !self
            .connections
            .lists_needs_you(&self.needs_you_by_workspace())
        {
            self.publish_workspaces();
        }
    }

    /// Gives window `w` the current count (one that just attached gets it
    /// even when it did not change).
    pub(super) fn give_needs_you(&mut self, w: WindowId) {
        let count = self.needs_you_count();
        self.connections.give_needs_you(w, count);
    }

    /// Applies `input` to `t`'s status and publishes a change.
    pub(super) fn status_input(&mut self, t: TerminalId, input: StatusInput) {
        if self.status.apply(t, input, self.now.at) {
            self.status_changed(&[t], ViewCause::Immediate);
        }
    }

    /// The Overview's Clear all: every live terminal, in every workspace,
    /// is seen. `Seen` clears only New output, Done and Failed, so applying
    /// it to all is exact. Output that arrived before Clear all but that the
    /// poll has not sampled yet is sampled first (its output counter only:
    /// no foreground, no timers), so it is seen too and does not come back
    /// as New output at the next poll (#342). Output after Clear all is
    /// left to the poll.
    pub(super) fn mark_all_seen(&mut self) {
        let now = self.now.at;
        let changed: Vec<TerminalId> = self
            .terminals
            .ids()
            .filter(|t| {
                let sampled = self
                    .status
                    .sample_output(*t, self.terminals.activity(), now);
                self.status.apply(*t, StatusInput::Seen, now) | sampled
            })
            .collect();
        self.status_changed(&changed, ViewCause::Immediate);
    }

    /// Every poll: samples the output counter and the foreground process of
    /// every live terminal, attached or not (one `foreground_pid` ioctl
    /// each, shared with the busy flags of `poll_busy` and the agent host's
    /// foreground reports; the shell owns the foreground when that pid is
    /// its own, except in a terminal running a launch's command or a program
    /// that replaced the shell: `shell_owns`), looks at a program
    /// new in front (`poll_front`), reports status app
    /// changes to the agent host, and lets due timers fire.
    pub(super) fn poll_status(&mut self) {
        let now = self.now.at;
        let mut changed: Vec<TerminalId> = Vec::new();
        let live: Vec<TerminalId> = self.terminals.ids().collect();
        for t in live {
            let Some(h) = self.terminals.get(t) else {
                continue;
            };
            let pid = h.foreground_pid();
            let shell = self.shell_owns(t, pid, h);
            if self.poll_front(t, (pid, shell), None, ViewCause::Immediate) {
                changed.push(t);
            }
            self.agents.foreground(t, pid, shell);
            if let Some(info) = self.model.terminal(t)
                && info.detected.is_some()
            {
                self.agents.sample_title(t, &info.title);
            }
            // The shell's return drops a program's working records.
            self.agents.status_app(t, self.status.board().app(t));
        }
        for t in self.status.tick_all(now) {
            if !changed.contains(&t) {
                changed.push(t);
            }
        }
        self.status_changed(&changed, ViewCause::Immediate);
    }

    /// The part of a poll that goes by what is in front of terminal `t`: process `pid`, and whether that is its shell.
    /// Samples the status, then looks at a program new in front. `found` is what was recognised in `pid` just now. A
    /// change to the Overview counts as `cause`d. True when the status or the place may have changed.
    pub(super) fn poll_front(
        &mut self,
        t: TerminalId,
        (pid, shell): (Option<u32>, bool),
        found: Option<ProgramFact>,
        cause: ViewCause,
    ) -> bool {
        let Some(h) = self.terminals.get(t) else {
            return false;
        };
        let now = self.now.at;
        // The Overview shows each terminal's busy flag.
        if self.status.board().sampled_shell_foreground(t) != Some(shell) {
            self.overview.mark_stale_by(cause);
        }
        let sampled = self.status.sample(t, self.terminals.activity(), shell, now);
        let state = (&mut self.status, &mut self.model);
        self.programs.poll((t, h), (pid, shell), found, state, now) | sampled
    }

    /// `StatusBoard::shell_owns`, but not for a process recognised as a program such as ssh. A shell that became one
    /// keeps its pid, and the marks of the shell on the far side then end the command that the board goes by.
    pub(super) fn shell_owns(&self, t: TerminalId, pid: Option<u32>, h: &dyn TerminalIo) -> bool {
        self.status.board().shell_owns(t, pid, h) && self.programs.found_pid(t) != pid
    }

    /// Whether closing terminal `t` would end a running program, for the busy
    /// flags: one in front at the last poll (asked of the terminal before the
    /// first), or an agent behind the shell. False for a terminal the router
    /// does not hold.
    pub(super) fn running(&self, t: TerminalId) -> bool {
        self.terminals.get(t).is_some_and(|h| {
            self.agents.background(t) || !self.status.board().shell_in_foreground(t, h)
        })
    }

    /// [`running`](Self::running) at this moment: what is in front is asked of
    /// the terminal, whatever the last poll saw. False for a shell that has its
    /// own foreground with no agent behind it, and once `t`'s process has ended.
    pub(super) fn running_now(&self, t: TerminalId) -> bool {
        self.terminals.get(t).is_some_and(|h| {
            h.foreground_pid()
                .is_some_and(|pid| self.agents.background(t) || !self.shell_owns(t, Some(pid), h))
        })
    }

    /// Between polls: lets status timers fire once one is due.
    pub(super) fn tick_status(&mut self) {
        let changed = self.status.tick_due(self.now.at);
        self.status_changed(&changed, ViewCause::Immediate);
    }

    /// A notification from terminal `t`'s program: it feeds `t`'s status
    /// and, within the flood guard (consulted once per event), goes as one
    /// `TerminalNotification` to the window whose workspace holds `t` (which
    /// ignores it) and to every tray helper (the only source of desktop
    /// notifications), whether or not a window holds `t`. With neither it is
    /// dropped. Sent before the loop publishes the Overview, so the helper
    /// sees it before the status it may cause. True when `t`'s status, message
    /// or title changed.
    pub(super) fn program_notification(
        &mut self,
        t: TerminalId,
        n: &TerminalNotification,
        now: Instant,
    ) -> bool {
        let changed = self
            .status
            .apply(t, StatusInput::Notification(n.status_text()), now);
        if self
            .status
            .allow_notification(t, now, self.intervals.notify_window)
        {
            let msg = ServerMsg::TerminalNotification(notification_view(t, n));
            if let Some(w) = self.connections.holder_of(t) {
                self.connections.send(w, msg.clone());
            }
            self.connections.tell_trays(&msg);
        }
        changed
    }

    /// Marks the Overview stale (paced when `cause` is output), and
    /// refreshes each workspace holding one of `ts` whose shown statuses (tab
    /// statuses or terminal views) or tab titles (a status record's title
    /// names its tab) differ from the last view sent: at once, or paced when
    /// `cause` is output (`paced_refresh`). A window whose paced view waits is
    /// skipped for output: that view carries the change, and comparing would
    /// read folders.
    pub(super) fn status_changed(&mut self, ts: &[TerminalId], cause: ViewCause) {
        if ts.is_empty() {
            return;
        }
        // The Overview shows every terminal, so it is stale even when no
        // window holds one of `ts`.
        self.overview.mark_stale_by(cause);
        let inputs = self.view_inputs();
        let stale: Vec<WorkspaceId> = self
            .connections
            .windows()
            .filter(|(_, c)| ts.iter().any(|t| c.terms.contains(t)))
            .filter(|(w, _)| cause == ViewCause::Immediate || !self.view_pace.is_pending(*w))
            .filter(|(w, c)| {
                self.model
                    .workspace(c.workspace)
                    .is_some_and(|wk| status_parts(wk, &self.model, &inputs) != c.sent_status)
                    || self.titles_changed(*w)
            })
            .map(|(_, c)| c.workspace)
            .collect();
        for ws in stale {
            match cause {
                ViewCause::Output => self.refresh_from_output(ws),
                ViewCause::Immediate => self.refresh(ws),
            }
        }
    }
}
