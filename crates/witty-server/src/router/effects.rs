//! Applying model effects. New effects join the tail of the queue and
//! windows see the resulting views once the queue is empty.

use std::collections::VecDeque;

use witty_core::{Effect, TerminalId, UnixSeconds, WorkspaceId};
use witty_protocol::ServerMsg;
use witty_protocol::convert::session_views;

use super::Router;

impl Router {
    /// Quit and End Everything: stops listening (it always ends in an exit,
    /// see `exit`), notes every terminal's folder, then ends them all
    /// (sessions go to Recently closed; the windows are closed when the
    /// returned effects are applied). The user's Quit and End Everything
    /// also clears the saved layouts ([`quit_all_clearing`](Self::quit_all_clearing)).
    pub(super) fn end_everything(&mut self, now: UnixSeconds) -> Vec<Effect> {
        self.ending = true;
        self.stop_listening();
        let ts: Vec<TerminalId> = self.terminals.ids().collect();
        self.observe_cwds(&ts);
        self.model.quit_all(now)
    }

    /// Executes effects in order; effects produced while doing so are appended. A terminal the model ended before its
    /// turn to start is not started. A start that fails drops its terminal; one reopened from Recently closed or
    /// restored puts its session back there ([`witty_core::Model::drop_unstarted`]). A take-over that fails does the same, but
    /// records one in "Recovered" as one that exited ([`witty_core::Model::failed_at_start`]): it has no saved session, even when
    /// the layouts name it in a tab the restore skipped. Views are sent once at the end.
    pub(super) fn apply(&mut self, fx: Vec<Effect>) {
        self.overview.mark_stale();
        let mut queue: VecDeque<Effect> = fx.into();
        let mut changed: Vec<WorkspaceId> = Vec::new();
        let mut persisted = false;
        while let Some(effect) = queue.pop_front() {
            match effect {
                // It ended before its turn to start (a scratch terminal, with its workspace): no shell starts only to
                // be killed. An `AdoptTerminal` goes on: its program runs, and is closed once taken over.
                Effect::SpawnTerminal { id, .. } if self.model.terminal(id).is_none() => {
                    tracing::debug!(terminal = id.get(), "ended before it started");
                }
                // While an upgrade runs nothing starts a terminal, whatever asks (a tab placed late, a workspace
                // kept open): one started now would be missing from what the new server takes over, and read by
                // both servers after the handover. It is refused, as a spawn that failed.
                Effect::SpawnTerminal { id, .. } if self.takeover.is_active() => {
                    tracing::warn!(
                        terminal = id.get(),
                        "a terminal would start during an upgrade; refused"
                    );
                    queue.extend(self.drop_unstarted(id));
                }
                e @ Effect::SpawnTerminal { .. } if self.starts.hold_restore() => {
                    self.starts.pending.push_back(e);
                }
                Effect::SpawnTerminal { id, cwd, launch } => {
                    self.track_status(id);
                    match self.spawn(id, cwd.as_deref(), &launch) {
                        Ok(()) => {
                            self.connections.forget_failed_start();
                            // A launched command's start is known only at its exit (`terminal_ended`).
                            if launch.command.is_empty() {
                                self.model.start_known(id);
                            }
                            // Saved in this turn: a crash right after finds it in its place, not in "Recovered".
                            self.layouts.changed_now(self.now.at);
                            self.follow_folder(id);
                            self.agent_terminal_started(id, cwd);
                        }
                        Err(e) => {
                            self.untrack_status(id);
                            tracing::error!(terminal = id.get(), error = %e, "could not start terminal");
                            // Held for a window attaching now, though its workspace may end with this terminal and
                            // close it: the next then reads why. Otherwise, with no window open, it is only logged:
                            // a restore counts those it could not start (`apply_restored`), and any other start was
                            // asked for by a window that has left, or by the tray.
                            self.connections
                                .tell_of_failed_start(format!("Could not start a terminal: {e}"));
                            queue.extend(self.drop_unstarted(id));
                        }
                    }
                }
                Effect::AdoptTerminal { id } => {
                    self.track_status(id);
                    match self.adopt(id) {
                        Ok(()) => {
                            self.model.start_known(id);
                            // As for a terminal started.
                            self.layouts.changed_now(self.now.at);
                            self.follow_folder(id);
                            let info = self.model.terminal(id);
                            let cwd = info.and_then(|i| i.cwd.path()).map(str::to_owned);
                            // As for a command started here (`spawn_command`): its pid does not tell it from a shell.
                            if info.is_some_and(|i| !i.launched.is_empty()) {
                                self.status.mark_command(id);
                            }
                            self.agent_terminal_started(id, cwd);
                        }
                        Err(e) => {
                            self.untrack_status(id);
                            tracing::warn!(
                                terminal = id.get(),
                                error = %e,
                                "could not take over a terminal; closed it in the keeper"
                            );
                            // Saved in this turn, as for a start that failed (`Router::drop_unstarted`).
                            self.layouts.changed_now(self.now.at);
                            queue.extend(self.model.failed_at_start(id, self.now.unix));
                        }
                    }
                }
                Effect::TypeAtFirstPrompt { id, text } => self.type_at_first_prompt(id, text),
                Effect::KillTerminal(t) => {
                    self.forget_previews(t);
                    self.forget_terminal(t);
                    self.context.forget(t);
                    self.terminals.kill(t);
                }
                Effect::PersistRecentlyClosed => {
                    self.persist.save(self.model.recently_closed().to_vec());
                    persisted = true;
                }
                Effect::WorkspaceChanged(ws) => {
                    self.prune_git(ws);
                    if !changed.contains(&ws) {
                        changed.push(ws);
                    }
                }
                Effect::CloseWindow(w) => self.close_window(w),
                Effect::WorkspaceEnded { workspace, window } => {
                    queue.extend(self.workspace_ended(window, workspace));
                }
                // Checked after every message in `run`.
                Effect::ServerMayExit => {}
                Effect::WorkspaceFull(ws) => self.workspace_full(ws, false),
                Effect::GitTabsFull(ws) => self.workspace_full(ws, true),
            }
        }
        for ws in changed {
            self.refresh(ws);
        }
        if persisted {
            self.publish_recently_closed();
        }
        self.publish_workspaces();
    }

    fn publish_recently_closed(&mut self) {
        let msg = ServerMsg::ClosedSessions(session_views(self.model.recently_closed()));
        self.connections.broadcast(&msg);
        self.connections.tell_observers(&msg);
    }

    /// Drops terminal `id`, whose start failed or was refused, from the model, and saves the layouts in this turn: a
    /// server started after a crash would else restore it again, and record its session once more if it fails again.
    fn drop_unstarted(&mut self, id: TerminalId) -> Vec<Effect> {
        let fx = self.model.drop_unstarted(id, self.now.unix);
        self.layouts.changed_now(self.now.at);
        fx
    }
}
