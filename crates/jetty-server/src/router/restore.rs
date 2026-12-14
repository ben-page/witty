//! Saved workspace layouts (ADR-0034): restored at start as detached workspaces with fresh shells, or with the
//! terminals a crashed server left taken over in their places (ADR-0037); saved as they change, kept through a
//! restart, cleared by Quit and End Everything; and a restored terminal's held command, run or dismissed when its
//! window answers the re-run prompt.

use jetty_core::{CommandPhase, Effect, TerminalId, WindowId};
use jetty_protocol::ServerMsg;

use super::Router;
use super::panics::contained;

impl Router {
    /// Takes from the keeper the terminals a crashed server left, for [`restore_layouts`](Self::restore_layouts)
    /// to take over. Called once, as the router starts: the keeper's answer is the one wait before the loop
    /// (bounded by the keeper link).
    pub(super) fn take_orphans(&mut self) {
        let taken = self.terminals.take_orphans();
        if taken > 0 {
            tracing::info!(
                terminals = taken,
                "the keeper handed over a crashed server's terminals"
            );
        }
    }

    /// Restores the layouts loaded at start, once, taking over the terminals the keeper handed over: each in the
    /// place its id has in the layouts, the rest in a workspace named "Recovered" (`Model::restore`). Any the model
    /// did not take, and all of them if the restore panics, are closed in the keeper.
    pub(super) fn restore_layouts(&mut self) {
        let Some(saved) = self.to_restore.take() else {
            return;
        };
        let adopted = self.terminals.orphan_ids();
        if saved.workspaces.is_empty() && adopted.is_empty() {
            return;
        }
        let count = saved.workspaces.len();
        let (model, agents) = (&mut self.model, &self.agents);
        let resume = |a: &_, s: &_| agents.resume_command(a, s);
        // A file that makes the restore panic must not make every later start panic: it is replaced by an empty one.
        let Some(fx) = contained("restoring the saved layouts", || {
            model.restore(saved, &adopted, &resume, self.now.unix)
        }) else {
            self.persist.save_layout(self.layouts.clear());
            self.terminals.close_orphans_left();
            return;
        };
        tracing::info!(
            workspaces = count,
            taken_over = adopted.len(),
            "restored the saved workspace layouts"
        );
        self.apply(fx);
        self.terminals.close_orphans_left();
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
        // Asked only for a run: busy unless both the busy flag's answer (`poll_busy`) and the terminal asked now say
        // the shell owns the foreground, so the command is typed neither while the window is shown busy nor into a
        // program started since the last poll. A terminal the router no longer holds is not running a program.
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
                let bracketed = h.shared().with(|s| s.modes().bracketed_paste);
                h.write(jetty_core::rerun_input(&text, bracketed));
            });
        }
        self.apply(vec![Effect::WorkspaceChanged(ws)]);
    }
}

#[cfg(test)]
mod tests;
