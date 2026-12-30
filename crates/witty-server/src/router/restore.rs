//! Saved workspace layouts (ADR-0034): restored at start as detached workspaces with fresh shells, or with the
//! terminals a crashed server left taken over in their places (ADR-0037) and those that ended during the restart
//! recorded as closed (#439); a file whose restore panics is cleared,
//! and every terminal taken over then goes to the "Recovered" workspace (closed in the keeper only if that recovery
//! panics too, or for an id the model refuses); saved as they change, kept through a restart, cleared by Quit and End
//! Everything; and a restored terminal's held command, run or dismissed when its window answers the re-run prompt.
//!
//! A terminal the keeper hands over after the take at start (its list was not whole) is taken over by the running
//! server into the "Recovered" workspace (`Model::recover_late`). It is let go instead while everything ends or once
//! the server decided to exit (closed in the keeper; the exit closes those still in the inbox, see `exit`). While this
//! server hands itself to a newer build's, it is held until the upgrade ends: taken over if the upgrade aborts, closed
//! in the keeper if a stop ends it, and on success only its copies here are dropped, the new server having taken it
//! from the keeper (see `takeover`). While this server is the new one, only its copies are dropped: the keeper keeps
//! it. If its id is one this server holds, with the same program, it is the same terminal handed over twice: its copies
//! are dropped.
//!
//! The id is not one this server issued to a terminal of its own (#604). After a take that was not whole, no fresh
//! shell keeps a saved id, and the `LATE_ID_ROOM` ids past every saved one are never issued, even when nothing was
//! saved or the restore panics. An id unsaved at the crash is normally a few past the last saved, since starting a
//! terminal saves the layouts in the same turn. The room is the bound: an id beyond it can still meet a terminal of
//! this server. That takes, for example, a crashed server whose saves had failed through that many ids, or that had
//! itself started with such a take and crashed before its first save, or a layout file that cannot be read: the room
//! then starts past Recently closed and the orphans already taken, not past the ids the crashed server had saved. The
//! orphan is then closed in the keeper, as one the model refuses is: no program may run unseen (ADR-0037).

use witty_core::{
    CommandPhase, Effect, MAX_WORKSPACE_TERMINALS, Model, SavedLayout, SavedWorkspace, SessionId,
    Taken, TerminalId, WindowId,
};
use witty_protocol::{ServerMsg, WireName};

use super::Router;
use super::panics::contained;
use crate::Orphan;

/// Logs each saved workspace of more terminals than a workspace holds: the restore keeps its tabs while they fit and
/// starts no fresh shell for the rest; a terminal taken over among them goes to "Recovered" (`Model::restore`, core
/// invariant 7). Core is pure, so the log is here. Both restores call it: a plain start's and an upgrade's.
pub(in crate::router) fn warn_over_the_cap(saved: &SavedLayout) {
    for sw in &saved.workspaces {
        let terminals = restorable_terminals(sw);
        if terminals > MAX_WORKSPACE_TERMINALS {
            tracing::warn!(
                workspace = %WireName::cut(sw.name.as_str()),
                terminals,
                cap = MAX_WORKSPACE_TERMINALS,
                "a saved workspace holds more terminals than a workspace can; the tabs that do not fit start no shell (one taken over goes to \"Recovered\")"
            );
        }
    }
}

/// The terminals of `sw` its restore would place, room allowing: those of the tabs a restore brings back
/// ([`SavedTab::restorable`](witty_core::SavedTab::restorable); a deeper tab is skipped whole) and its scratch.
fn restorable_terminals(sw: &SavedWorkspace) -> usize {
    sw.tabs
        .iter()
        .filter(|t| t.restorable())
        .map(|t| t.terminals().len())
        .sum::<usize>()
        + usize::from(sw.scratch.is_some())
}

impl Router {
    /// Takes from the keeper the terminals a crashed server left, for [`restore_layouts`](Self::restore_layouts)
    /// to take over. Called once, as the router starts: the keeper's answer is the one wait before the loop
    /// (bounded by the keeper link).
    pub(super) fn take_orphans(&mut self) {
        let (taken, ended, whole) = self.terminals.take_orphans();
        self.orphans_whole = whole;
        self.ended_at_start = ended;
        if !whole {
            tracing::warn!(
                "the keeper's list of orphans was not whole; the ids of late ones stay free"
            );
        }
        if taken > 0 {
            tracing::info!(
                terminals = taken,
                "the keeper handed over a crashed server's terminals"
            );
        }
    }

    /// Restores the layouts loaded at start, once, taking over the terminals the keeper handed over: each in the place
    /// its id has in the layouts, the rest in a workspace named "Recovered" (`Model::restore_taken`). A saved terminal
    /// the keeper reported ended during the restart (#439) is recorded as closed, as a live exit is, and its command is
    /// not offered again; each such code is logged, even for an id no saved layout names (nothing to record it
    /// against). One that cannot be taken over is closed in the keeper, and its saved session goes to Recently closed
    /// whole (`Model::failed_at_start`). With nothing saved and nothing taken over it still runs when the keeper's list
    /// was not whole, to leave the ids of late orphans free. If the restore panics, the saved layouts are cleared and
    /// every one taken over goes to "Recovered" ([`recover_orphans`](Self::recover_orphans)), and those ended are not
    /// recorded. Any the model did not take are closed in the keeper.
    pub(super) fn restore_layouts(&mut self) {
        let Some(saved) = self.to_restore.take() else {
            return;
        };
        let ended: Vec<TerminalId> = std::mem::take(&mut self.ended_at_start)
            .into_iter()
            .map(|e| {
                tracing::info!(
                    terminal = e.id.get(),
                    code = ?e.code,
                    "the keeper reported a terminal ended during the restart"
                );
                e.id
            })
            .collect();
        let adopted = self.terminals.orphan_ids();
        if self.orphans_whole && saved.workspaces.is_empty() && adopted.is_empty() {
            return;
        }
        let count = saved.workspaces.len();
        warn_over_the_cap(&saved);
        let (model, agents) = (&mut self.model, &self.agents);
        let resume = |a: &_, s: &_| agents.resume_command(a, s);
        let (whole, now) = (self.orphans_whole, self.now.unix);
        let Some(fx) = contained("restoring the saved layouts", || {
            let taken = Taken {
                adopted: &adopted,
                ended: &ended,
                // A list that is not whole leaves every id a late orphan may have free.
                reserving: !whole,
            };
            model.restore_taken(saved, &taken, &resume, now)
        }) else {
            // A file that makes the restore panic must not make every later start panic: it is replaced by an
            // empty one.
            self.persist.save_layout(self.layouts.clear());
            self.recover_orphans(&adopted);
            return;
        };
        // Run with nothing saved, only to leave ids free, it restored nothing.
        if count + adopted.len() + ended.len() > 0 {
            tracing::info!(
                workspaces = count,
                taken_over = adopted.len(),
                ended = ended.len(),
                "restored the saved workspace layouts"
            );
        }
        self.apply_restored(fx);
        self.terminals.close_orphans_left();
    }

    /// Applies `fx`, the starts and take-overs a restore asks for, and holds one notice for the first window when some
    /// failed: no window is there yet to be told of each. It counts the sessions this puts in Recently closed and the
    /// list keeps, so not the terminals that ended during the restart, which the model recorded before.
    pub(super) fn apply_restored(&mut self, fx: Vec<Effect>) {
        let before: Vec<SessionId> = self.model.recently_closed().iter().map(|r| r.id).collect();
        for wk in self.model.workspaces() {
            if let Some(path) = &wk.directory {
                let id = self.placement.directory_probe(wk.id);
                self.context
                    .probe(id, witty_core::ContextFolder::as_given(path.clone()));
            }
        }
        self.starts.begin_restore(self.intervals.start_wait);
        self.apply(fx);
        self.starts.end_restore();
        let closed = self.model.recently_closed();
        match closed.iter().filter(|r| !before.contains(&r.id)).count() {
            0 => {}
            1 => self.connections.hold_unstarted(
                "1 terminal could not start again and is in Recently Closed.".to_owned(),
            ),
            n => self.connections.hold_unstarted(format!(
                "{n} terminals could not start again and are in Recently Closed."
            )),
        }
    }

    /// Start one fresh shell left over from boot. A terminal closed in the
    /// meantime needs no shell. Windows that already saw the model need the
    /// handle too, even when the set of visible ids stayed the same.
    pub(super) fn resume_restore(&mut self) {
        let Some(effect @ Effect::SpawnTerminal { id, .. }) = self.starts.pending.pop_front()
        else {
            return;
        };
        let Some(ws) = self.model.workspace_of(id) else {
            return;
        };
        self.apply(vec![effect, Effect::WorkspaceChanged(ws)]);
        if !self.terminals.contains(id) {
            return;
        }
        let viewers: Vec<_> = self
            .connections
            .iter()
            .filter_map(|(w, c)| c.streamed().contains(&id).then_some(w))
            .collect();
        for w in viewers {
            if let Some(c) = self.connections.get(w)
                && !self.terminals.show(&c.link, c.streamed())
            {
                self.connections.mark_overflowed(w);
            }
        }
        if let Some(w) = self.connections.holder_of(id) {
            self.terminals_entered(w, &[id]);
            self.poll_busy(w);
        }
    }

    /// After the restore of the saved layouts panicked: rebuilds the model, whose invariants the panic may have
    /// broken, from its Recently closed list (empty if reading it panics too), and takes over every orphan
    /// `adopted` into "Recovered", one tab each. Its ids go on past the old model's, so the room the restore left for
    /// late orphans stays. Only if that panics too are they closed in the keeper.
    fn recover_orphans(&mut self, adopted: &[TerminalId]) {
        let recent = contained("reading Recently closed after a failed restore", || {
            self.model.recently_closed().to_vec()
        })
        .unwrap_or_default();
        let mut model = Model::new(recent).with_name_seed(super::name_seed());
        model.issue_after(&self.model);
        self.model = model;
        let (model, agents) = (&mut self.model, &self.agents);
        let resume = |a: &_, s: &_| agents.resume_command(a, s);
        if let Some(fx) = contained("recovering the terminals taken over", || {
            model.restore(SavedLayout::default(), adopted, &resume, self.now.unix)
        }) {
            tracing::warn!(
                taken_over = adopted.len(),
                "the saved layouts could not be restored; every terminal taken over is in \"Recovered\""
            );
            self.apply_restored(fx);
        }
        self.terminals.close_orphans_left();
    }

    /// Takes over `orphan`, which the keeper handed over after [`take_orphans`](Self::take_orphans) returned, into
    /// "Recovered", holds it while an upgrade runs, or lets it go, as the module docs say.
    pub(super) fn late_orphan(&mut self, orphan: Orphan) {
        let (id, pid) = (orphan.id, orphan.pid);
        if self.ending {
            tracing::info!(
                terminal = id.get(),
                "an orphan came while everything ends; closed it"
            );
            self.terminals.close_orphan(orphan);
            return;
        }
        if self.takeover.handing_over() {
            tracing::info!(
                terminal = id.get(),
                "an orphan came during an upgrade; held until it ends"
            );
            self.takeover.hold_orphan(orphan);
            return;
        }
        if self.takeover.is_incoming() {
            tracing::info!(
                terminal = id.get(),
                "an orphan came while taking over from an older server; left with the keeper"
            );
            return;
        }
        if let Some(held) = self.terminals.get(id) {
            if held.shell_pid() == pid {
                tracing::warn!(
                    terminal = id.get(),
                    pid,
                    "the keeper handed over a terminal this server holds; dropped the copies"
                );
            } else {
                tracing::warn!(
                    terminal = id.get(),
                    pid,
                    "an orphan came whose id a terminal of this server has; closed it"
                );
                self.terminals.close_orphan(orphan);
            }
            return;
        }
        let fx = self.model.recover_late(id, self.now.unix);
        if fx.is_empty() {
            tracing::warn!(
                terminal = id.get(),
                pid,
                "an orphan came that cannot be taken over; closed it"
            );
            self.terminals.close_orphan(orphan);
            return;
        }
        tracing::info!(
            terminal = id.get(),
            "took over an orphan that came after the take, into \"Recovered\""
        );
        self.terminals.keep_late_orphan(orphan);
        self.apply(fx);
    }

    /// Sends the layouts to the persist thread when a save is due and they changed.
    pub(super) fn save_layouts_if_due(&mut self) {
        if let Some(l) = self.layouts.due(self.now.at, || self.model.saved_layout()) {
            self.persist.save_layout(l);
        }
    }

    /// `SIGTERM` (a reboot, a logout, a newer client restarting the server): notes every terminal's folder, saves the
    /// layouts (unless a terminal already ended on its own, see `LayoutSaver::freeze`), and ends every terminal
    /// without recording it in Recently closed: the next server restores them.
    pub(super) fn end_for_restart(&mut self) -> Vec<Effect> {
        // Before anything is closed, as for Quit and End Everything (see `exit`).
        self.stop_listening();
        let ts: Vec<TerminalId> = self.terminals.ids().collect();
        self.observe_cwds(&ts);
        if let Some(l) = self.layouts.freeze(|| self.model.saved_layout()) {
            self.persist.save_layout(l);
        }
        // The terminals below end, but their agents come back to their messages.
        self.save_messages();
        self.messages.freeze();
        self.model.end_for_restart()
    }

    /// The user's Quit and End Everything: [`end_everything`](Self::end_everything), and the saved layouts are
    /// cleared at once, so nothing is restored.
    pub(super) fn quit_all_clearing(&mut self) -> Vec<Effect> {
        let fx = self.end_everything(self.now.unix);
        self.persist.save_layout(self.layouts.clear());
        fx
    }

    /// Window `w` answered terminal `t`'s re-run prompt: with `run`, its held command is typed at the shell's prompt;
    /// without, it is dropped. A terminal running a program keeps
    /// its command held and the window is told why. Only a terminal of `w`'s workspace.
    pub(super) fn answer_held(&mut self, w: WindowId, t: TerminalId, run: bool) {
        if self.owned(w, t).is_none() {
            return;
        }
        let Some(ws) = self.model.workspace_of(t) else {
            return;
        };
        // Asked only for a run: busy unless both the last poll and the terminal asked now say the shell owns the
        // foreground, so the command is typed neither while the window is shown a program in front nor into one
        // started since that poll. An agent behind the shell does not count: its prompt takes the command. A
        // terminal the router no longer holds is not running a program.
        let board = self.status.board();
        let busy = run
            && (self
                .terminals
                .get(t)
                .is_some_and(|h| !(board.shell_in_foreground(t, h) && board.shell_owns_now(t, h)))
                || self
                    .model
                    .terminal(t)
                    .is_some_and(|i| i.command.phase() == CommandPhase::Running));
        if busy {
            self.connections.send(
                w,
                ServerMsg::notice("A program is running in that terminal; its held command waits."),
            );
            return;
        }
        let Some(text) = self.model.take_held(t) else {
            return;
        };
        // Saved in this turn: a crash right after must not offer the command again.
        self.layouts.changed_now(self.now.at);
        // Typed at once, in the terminal's paste mode: the window asks only once the shell is shown, and a shell
        // without integration reports no prompt to wait for.
        if run {
            self.guarded(w, t, "run held command", |h| {
                let bracketed = h.shared().input_modes().bracketed_paste();
                h.write(witty_core::rerun_input(&text, bracketed));
            });
        }
        self.apply(vec![Effect::WorkspaceChanged(ws)]);
    }
}

#[cfg(test)]
pub(in crate::router) mod cap_tests;
#[cfg(test)]
mod ended_tests;
#[cfg(test)]
mod late_tests;
#[cfg(test)]
mod locked_tests;
#[cfg(test)]
mod tests;
