//! Status per terminal: the router's glue to `jetty_core::StatusEngine`.
//!
//! Every live terminal, attached or not, has an engine on the
//! [`StatusBoard`]. Signals reach it from four places: terminal events
//! (program reports, bells, notifications), command marks
//! (`Router::on_command_event`), client commands (input, paste, `MarkSeen`)
//! and the poll, which samples each terminal's output counter and
//! foreground process. Clear all (`MarkAllSeen`) samples the output
//! counters too, before it marks them seen. A change refreshes the
//! workspace showing the terminal only when a status it shows actually
//! changed.

use std::time::{Duration, Instant};

use jetty_core::{Attention, StatusInput, TerminalId, TerminalNotification, WindowId, WorkspaceId};
use jetty_protocol::ServerMsg;

use super::Router;
use crate::view::status_parts;
use jetty_protocol::convert::notification_view;

mod board;
#[cfg(test)]
mod tests;

pub(crate) use board::StatusBoard;
pub(super) use board::publish_visibility;

impl Router {
    /// Time since the server started: the status engines' clock.
    pub(super) fn since_start(&self) -> Duration {
        self.now.at.saturating_duration_since(self.epoch)
    }

    /// Terminal `t` is starting: its output is counted and it gets a status.
    pub(super) fn track_status(&mut self, t: TerminalId) {
        self.terminals.count_output(t);
        let now = self.since_start();
        self.status.register(t, now);
    }

    /// Terminal `t` is gone (or never started): its status goes with it.
    pub(super) fn untrack_status(&mut self, t: TerminalId) {
        self.terminals.uncount_output(t);
        self.status.forget(t);
    }

    /// How many live terminals need the user: Needs you and not muted (the
    /// rule `jetty-tray` applies to the Overview). Counts across every
    /// workspace, so moving a terminal between workspaces does not change it.
    pub(super) fn needs_you_count(&self) -> u32 {
        let n = self
            .status
            .needs_you()
            .filter(|t| {
                self.model
                    .terminal(*t)
                    .is_some_and(|i| i.attention != Attention::Muted)
            })
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }

    /// Gives every window the needs-you count when it differs from the one
    /// last sent.
    pub(super) fn publish_needs_you(&mut self) {
        let count = self.needs_you_count();
        self.connections.publish_needs_you(count);
    }

    /// Gives window `w` the current count (one that just attached gets it
    /// even when it did not change).
    pub(super) fn give_needs_you(&mut self, w: WindowId) {
        let count = self.needs_you_count();
        self.connections.give_needs_you(w, count);
    }

    /// Applies `input` to `t`'s status and publishes a change.
    pub(super) fn status_input(&mut self, t: TerminalId, input: StatusInput) {
        let now = self.since_start();
        if self.status.apply(t, input, now) {
            self.status_changed(&[t]);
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
        let now = self.since_start();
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
        self.status_changed(&changed);
    }

    /// Every poll: samples the output counter and the foreground process of
    /// every live terminal, attached or not (one `foreground_pid` ioctl
    /// each, shared with the busy flags of `poll_busy` and the agent host's
    /// foreground reports; the shell owns the foreground when that pid is
    /// its own, except in a terminal running a launch's command),
    /// reports status app changes to the agent host, and lets due timers
    /// fire.
    pub(super) fn poll_status(&mut self) {
        let now = self.since_start();
        let mut changed: Vec<TerminalId> = Vec::new();
        for (t, h) in self.terminals.iter() {
            let pid = h.foreground_pid();
            let shell = self.status.shell_owns(t, pid, h.shell_pid());
            // The Overview shows each terminal's busy flag.
            if self.status.foreground_is_shell(t) != Some(shell) {
                self.overview.mark_stale();
            }
            if self.status.sample(t, self.terminals.activity(), shell, now) {
                changed.push(t);
            }
            self.agents.foreground(t, pid, shell);
            // The shell's return drops a program's working records.
            self.agents.status_app(t, self.status.app(t));
        }
        for t in self.status.tick_all(now) {
            if !changed.contains(&t) {
                changed.push(t);
            }
        }
        self.status_changed(&changed);
    }

    /// Between polls: lets status timers fire once one is due.
    pub(super) fn tick_status(&mut self) {
        let now = self.since_start();
        if self.status.next_deadline().is_some_and(|d| d <= now) {
            let changed = self.status.tick_all(now);
            self.status_changed(&changed);
        }
    }

    /// When the next status timer is due, if one is pending.
    pub(super) fn status_wake(&self) -> Option<Instant> {
        self.status.next_deadline().map(|d| self.epoch + d)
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
        now: Duration,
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

    /// Marks the Overview stale, and refreshes each workspace holding one of
    /// `ts` whose shown statuses (tab statuses or terminal views) or tab
    /// titles (a status record's title names its tab) differ from the last
    /// view sent.
    pub(super) fn status_changed(&mut self, ts: &[TerminalId]) {
        if ts.is_empty() {
            return;
        }
        // The Overview shows every terminal, so it is stale even when no
        // window holds one of `ts`.
        self.overview.mark_stale();
        let stale: Vec<WorkspaceId> =
            self.connections
                .windows()
                .filter(|(_, c)| ts.iter().any(|t| c.terms.contains(t)))
                .filter(|(w, c)| {
                    self.model.workspace(c.workspace).is_some_and(|wk| {
                        status_parts(wk, &self.model, &self.status) != c.sent_status
                    }) || self.titles_changed(*w)
                })
                .map(|(_, c)| c.workspace)
                .collect();
        for ws in stale {
            self.refresh(ws);
        }
    }
}
