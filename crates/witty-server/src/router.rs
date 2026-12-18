//! The router thread: sole owner of the domain [`Model`] and the terminal
//! handles. It applies client commands, executes the model's [`Effect`]s,
//! publishes visibility for damage routing and sends workspace views, the
//! list of every workspace and the Overview.
//!
//! It never writes to a socket: everything for a client goes through that
//! client's `Outbox` (views and busy flags coalesced, the rest budgeted), so a
//! stuck client cannot stall it and one that stops reading is dropped. Nor does
//! it wait for a terminal's lock: what needs one runs on the asking window's
//! session (`crate::session`), and input is encoded without it.
//!
//! Each concern of the router is a child module (its loop is `serve`, windows coming and going `attach`, a view
//! sent at once `refresh`). This file keeps what they all share, so it stays whole: the router's state, its start,
//! the dispatch of each message and the applying of the model's effects.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use witty_core::{ContextAnswer, Effect, Model, TerminalId, UnixSeconds, WindowId, WorkspaceId};
use witty_protocol::{ClientMsg, CrashProtectionOffView, ServerMsg};

mod agents;
mod attach;
#[cfg(test)]
mod clock_tests;
mod closing;
mod commands;
mod connections;
mod context;
mod crash_protection;
mod end_workspace;
mod escape;
mod exit;
#[cfg(test)]
mod failed_start_tests;
mod folders;
mod git;
mod handoff;
mod held_presses;
#[cfg(test)]
mod helper_tests;
mod inbox;
mod input;
mod launch;
mod layout;
mod live_settings;
mod moment;
mod observers;
#[cfg(test)]
mod op_order_tests;
mod overview;
mod overview_actions;
mod paced_refresh;
mod panics;
#[cfg(test)]
mod placed_tests;
mod placement;
mod queries;
mod reattach;
mod refresh;
mod rerun;
mod restore;
mod serve;
#[cfg(test)]
mod single_window_tests;
mod status;
mod tab_drop;
mod takeover;
mod terminals;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod unstarted_tests;
mod view_pace;
mod windows;
mod workspaces;

use agents::Agents;
pub use agents::{AgentEvents, NoAgents};
use held_presses::HeldPresses;
pub use inbox::RouterInbox;
pub(crate) use moment::Moment;
pub(crate) use panics::panic_text;
// The tests drive the loop a turn at a time.
#[cfg(test)]
use serve::{Turn, Wake};
pub(crate) use status::StatusBoard;
use status::StatusTracker;

use crate::client::ClientLink;
use crate::helper::{Helper, HelperEnd};
use crate::latency::KeyStamps;
use crate::layout_saver::{LayoutSaver, SAVE_DELAY};
use crate::listener::{ListenPlan, Listening};
use crate::persist::PersistWriter;
use crate::{Intervals, LiveSettings, ServerConfig, ServerError};
use connections::{Connection, Connections};
use context::{ContextLookups, ContextToRouter};
use overview::Overview;
use placement::Placement;
use queries::LinkLookup;
use tab_drop::TabDrop;
use takeover::Takeover;
pub(crate) use takeover::TakeoverMsg;
use terminals::{Shells, Terminals};
use view_pace::ViewPace;
use witty_protocol::convert::session_views;

/// Size of a new terminal until its client sends `Resize`.
const INITIAL_SIZE: (u16, u16) = (80, 24);

/// Messages into the router.
pub(crate) enum RouterMsg {
    /// A client completed the handshake.
    Attach(ClientLink),
    /// A validated command from a client.
    FromClient(WindowId, ClientMsg),
    /// A client's connection ended.
    ClientGone(WindowId),
    /// A terminal's reader left events in its pending slot (see
    /// [`PendingEvents`]): sent once per empty-to-pending change.
    TermEvents(TerminalId),
    /// A terminal's process ended (with its exit code; `None` for a signal)
    /// and its output is drained.
    TermExited(TerminalId, Option<i32>),
    /// An answer from the context service.
    Context(ContextAnswer),
    /// A bounded Git read completed.
    Git(Box<git::Completion>),
    /// A live Git tab can check its snapshot for changes.
    GitChanged(git::Change),
    /// Status, prompt or final result from a supervised Git operation.
    GitAction(Box<git::Notice>),
    /// An event from the agent host.
    Agent(witty_core::AgentEvent),
    /// The tray helper process of a launch ended.
    HelperEnded(u64, HelperEnd),
    /// Work on a terminal off the router thread panicked (a session's
    /// snapshot, op or query; the `&'static str` says which): the terminal is
    /// stopped as after a router-side panic (see `panics`).
    TermPanicked(TerminalId, &'static str),
    /// The keeper is gone while the server runs (see `crate::keeper`).
    KeeperLost,
    /// The keeper handed over an orphan after the take at start (see `restore`).
    LateOrphan(crate::Orphan),
    /// An upgrade: the keeper asks this server to hand itself to a newer build's, or the takeover thread reports
    /// (see `takeover`).
    Takeover(TakeoverMsg),
}

/// How [`Router::run`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RouterEnd {
    /// The model allowed the exit, the inbox closed, or shutdown was asked.
    Clean,
    /// A panic no terminal could be blamed for ended everything.
    Panicked,
    /// A panic no terminal could be blamed for, with a keeper that keeps the
    /// terminals: every terminal was left to it, unended, as after a crash
    /// (see `panics`). The process exits at once, without dropping anything
    /// more, so the keeper restarts the server.
    LeftToKeeper,
    /// The server handed itself to a newer build's (see `takeover`): nothing
    /// of the router was dropped, and the process exits at once.
    HandedOver,
    /// The server was an upgrade's new server and did not take over (see
    /// `takeover`): nothing of the router was dropped, and the process exits
    /// at once.
    Aborted,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "flags set at different points of the restore and the exit; one state for them is a refactor of its own"
)]
pub(crate) struct Router {
    /// The listener, from [`run`](Self::run) until the router decides to
    /// exit (see `exit`). Declared first, so a router dropped without that
    /// stop (the router thread's own guard panicked, see `escape`) stops
    /// listening before anything else drops: the store's writer waits for
    /// its last save.
    listening: Option<Listening>,
    model: Model,
    persist: PersistWriter,
    /// When the workspace layouts are saved (ADR-0034).
    layouts: LayoutSaver,
    /// The layouts loaded at start, restored when the router starts.
    to_restore: Option<witty_core::SavedLayout>,
    /// Whether the keeper's list of orphans was whole (see `TakenOrphans`); false makes the restore leave every
    /// id a late orphan may have free.
    orphans_whole: bool,
    /// The terminals the keeper reported ended during the restart (see `TakenOrphans::ended`), for the restore to
    /// record as closed.
    ended_at_start: Vec<crate::EndedOrphan>,
    /// Every terminal, and what is kept per terminal.
    terminals: Terminals,
    starts: terminals::Starts,
    /// Every window, empty window and tray helper, and what was last sent to
    /// whom.
    connections: Connections,
    /// Whether the Overview is to be published, how often output may publish
    /// it, and its cut warnings.
    overview: Overview,
    /// Everything is ending (Quit All, a shutdown, a panic): an empty window
    /// no longer keeps the server (`keeping_alive`).
    ending: bool,
    /// Every window was told the server exits (`exit`'s `announce_exit`): told once.
    exit_announced: bool,
    /// After a panic no terminal could be blamed for, every terminal was
    /// left to the keeper (`panics`): the exit closes and saves nothing.
    left_to_keeper: bool,
    rx: Receiver<RouterMsg>,
    /// A message here ends everything (`SIGTERM`); replaced by `never()`
    /// once its sender is gone.
    shutdown: Receiver<()>,
    /// Settings that change while the server runs; see `live_settings`.
    live: Receiver<LiveSettings>,
    /// Until when a server no client has reached waits for one (see
    /// `exit`); `None` for ever.
    no_client_until: Option<Instant>,
    /// A tab dropped outside its window, offered to the others.
    tab_drop: TabDrop,
    /// This machine's host name: an OSC 7 folder from any other host is
    /// not a local folder.
    host_name: Option<String>,
    /// The time limits every decision here uses.
    intervals: Intervals,
    /// Longest selection answered in full.
    selection_limit: usize,
    /// Resolves terminals' contexts off this thread, and knows what was asked
    /// for each; answers come back as [`RouterMsg::Context`].
    context: ContextLookups,
    git: git::Reads,
    /// New tabs waiting for their folder's repo.
    placement: Placement,
    /// The clock as the current loop turn read it. Only [`turn`](Self::turn)
    /// writes it; everything a turn calls reads it, so a turn has one `now`.
    now: Moment,
    /// Every live terminal's status, the clock it counts from and the poll.
    status: StatusTracker,
    /// The agent host and the activity feed.
    agents: Agents,
    /// The tray helper's launcher and launch bookkeeping.
    helper: Helper,
    /// The latency trace's key stamps (see `crate::latency`).
    latency: Arc<KeyStamps>,
    /// Mouse presses reported to terminals and not yet released: released
    /// by the router once their window cannot reach their terminal.
    held_presses: HeldPresses,
    /// How long the exit waits for windows welcomed before it
    /// (`ExitWaits::handshake`; see `exit`).
    welcomed_wait: Duration,
    /// What answering `LinkAt` keeps between requests.
    links: LinkLookup,
    /// How often each window may be sent a view caused by terminal output (see `paced_refresh`).
    view_pace: ViewPace<WindowId>,
    /// An upgrade to a newer build's server, while one runs (see `takeover`).
    takeover: Takeover,
    #[cfg(feature = "testing")]
    fail_takeover_spawn: bool,
    /// After an upgrade that kept the layout, the wait of a plain attach for the relaunched windows (see
    /// `reattach`).
    reattach: Option<reattach::Reattach>,
    /// Why crash protection is off, once it is (see `crash_protection`).
    crash_protection_off: Option<CrashProtectionOffView>,
}

impl Router {
    pub(crate) fn new(
        cfg: ServerConfig,
        now: Moment,
        shutdown: Receiver<()>,
        latency: Arc<KeyStamps>,
    ) -> Result<Self, ServerError> {
        let (tx, rx) = cfg.inbox.into_parts();
        let waits = cfg.exit_waits;
        let recent = cfg.store.load().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "could not load Recently closed; starting empty");
            Vec::new()
        });
        let loaded = cfg
            .layouts
            .load()
            .inspect_err(|e| {
                tracing::warn!(error = %e, "could not load the workspace layouts; restoring none");
            })
            .ok();
        let context = cfg
            .context
            .start(Arc::new(ContextToRouter { tx: tx.clone() }));
        let persist =
            PersistWriter::spawn(cfg.store, cfg.layouts, waits.store).map_err(|source| {
                ServerError::Thread {
                    what: "persist",
                    source,
                }
            })?;
        // The settings are applied below, by `apply_settings` as on a reload:
        // until then the helper is not wanted, no terminal has a shell and
        // the status limits are the defaults.
        let helper = Helper::new(cfg.helper, tx.clone(), false, cfg.intervals.helper_window);
        let tx_takeover = tx.clone();
        let shells = Shells::new(cfg.integration_dir);
        let mut router = Self {
            listening: None,
            model: Model::new(recent).with_name_seed(name_seed()),
            persist,
            layouts: LayoutSaver::after_loading(SAVE_DELAY, loaded.as_ref()),
            to_restore: Some(loaded.unwrap_or_default()),
            orphans_whole: true,
            ended_at_start: Vec::new(),
            starts: terminals::Starts::default(),
            git: git::Reads::new(cfg.git.as_ref(), &tx).map_err(|source| ServerError::Thread {
                what: "git-read",
                source,
            })?,
            terminals: Terminals::new(cfg.spawner, cfg.keeper, shells, tx),
            connections: Connections::new(cfg.intervals.close_grace),
            overview: Overview::new(cfg.intervals.view_pace),
            ending: false,
            exit_announced: false,
            left_to_keeper: false,
            rx,
            shutdown,
            live: cfg.live,
            no_client_until: now.at.checked_add(waits.no_client),
            tab_drop: TabDrop::new(cfg.intervals.drop_claim),
            host_name: cfg.host_name,
            intervals: cfg.intervals,
            selection_limit: cfg.selection_limit,
            context: ContextLookups::new(context),
            placement: Placement::new(cfg.intervals.placement_wait),
            now,
            status: StatusTracker::new(now.at, cfg.intervals.busy_poll),
            agents: Agents::new(cfg.agents, cfg.hook_socket),
            helper,
            latency,
            held_presses: HeldPresses::default(),
            welcomed_wait: waits.handshake,
            links: LinkLookup::new(
                witty_platform::home_dir().and_then(|p| p.into_os_string().into_string().ok()),
            ),
            view_pace: ViewPace::new(cfg.intervals.view_pace),
            #[cfg(feature = "testing")]
            fail_takeover_spawn: cfg.fail_takeover_spawn,
            takeover: Takeover::new(tx_takeover, cfg.locks, cfg.layout_codec, cfg.takeover_hold),
            reattach: None,
            crash_protection_off: None,
        };
        router.apply_settings(cfg.settings);
        // No window is open yet: the first to attach is told.
        if let Some(why) = cfg.crash_protection_off {
            router.crash_protection_ends(why);
        }
        Ok(router)
    }

    /// Handles messages until the model allows the server to exit. A panic
    /// in a loop turn is contained (see `panics`): blamed on a terminal the
    /// router holds, it stops that terminal and the router goes on;
    /// otherwise everything is ended and the router returns
    /// [`RouterEnd::Panicked`], unless a keeper keeps the terminals: then
    /// they are left to it unended, no window is closed, and the router
    /// returns [`RouterEnd::LeftToKeeper`]. Once it decides to exit, it stops
    /// `listening` before it closes any window (see `exit`); then every
    /// window is closed (those welcomed before the stop too), the store is
    /// flushed (bounded) and every terminal is killed before it returns,
    /// each step run even if one before it panicked
    /// ([`finish_exit`](Self::finish_exit)). Once it has handed itself to a
    /// newer build's server (see `takeover`), it returns
    /// [`RouterEnd::HandedOver`] at once, dropping nothing. A panic that
    /// escapes this containment, from the start-up steps to the loop's end,
    /// is handled as a turn's panic no terminal is blamed for (see `escape`);
    /// what runs after the loop ([`conclude`](Self::conclude)) is outside
    /// that guard, its steps contained one by one.
    pub(crate) fn run(self, listening: Listening) -> RouterEnd {
        let _span = tracing::info_span!("router").entered();
        self.run_guarded(|r| {
            r.listening = Some(listening);
            r.tell_keeper_what_it_can_hand_over();
            // Before the restore, which places them, and before any window is served.
            r.take_orphans();
            r.restore_layouts();
            r.serve_loop()
        })
    }

    /// Takes over from an older build's server as `upgrade` says, starting to
    /// listen with `plan` once it has (see `takeover`), then serves as
    /// [`run`](Self::run) does. Returns [`RouterEnd::Aborted`] at once,
    /// dropping nothing, when it does not take over, a panic that escapes
    /// before it took over included (see `escape`).
    pub(crate) fn run_takeover(self, upgrade: crate::Upgrade, plan: ListenPlan) -> RouterEnd {
        let _span = tracing::info_span!("router").entered();
        self.run_guarded(|r| {
            // The layouts come from the older server, or from disk once it refused to send them.
            r.to_restore = None;
            r.begin_incoming(upgrade, plan);
            r.serve_loop()
        })
    }

    /// Quit and End Everything: stops listening (it always ends in an exit,
    /// see `exit`), notes every terminal's folder, then ends them all
    /// (sessions go to Recently closed; the windows are closed when the
    /// returned effects are applied). The user's Quit and End Everything
    /// also clears the saved layouts ([`quit_all_clearing`](Self::quit_all_clearing)).
    fn end_everything(&mut self, now: UnixSeconds) -> Vec<Effect> {
        self.ending = true;
        self.stop_listening();
        let ts: Vec<TerminalId> = self.terminals.ids().collect();
        self.observe_cwds(&ts);
        self.model.quit_all(now)
    }

    fn handle(&mut self, msg: RouterMsg) {
        // Any message may change the layouts; the saver writes only real changes, at most once per delay.
        self.layouts.changed(self.now.at);
        match msg {
            RouterMsg::Attach(link) => self.attach(link),
            // A window whose attach waits for the relaunched windows: what it sends waits behind it (see `reattach`).
            RouterMsg::FromClient(w, m) if self.reattach_holds(w, &m) => {
                self.hold_reattach_command(w, m);
            }
            // While an upgrade runs, no input reaches a terminal and no terminal starts: what arrives is held until
            // it ends (see `takeover`).
            RouterMsg::FromClient(w, m) if self.takeover.holds(w, &m) => self.takeover.hold(w, m),
            RouterMsg::FromClient(w, m) => {
                // A window waiting to attach leaves too.
                if matches!(m, ClientMsg::Detach) {
                    self.takeover.forget_window(w);
                    self.forget_reattach_window(w);
                }
                self.command(w, m);
            }
            RouterMsg::ClientGone(w) => self.detach(w),
            RouterMsg::TermEvents(t) => self.term_events(t),
            RouterMsg::TermExited(t, code) if self.takeover.handing_over() => {
                self.takeover.defer_exit(t, code, self.now);
            }
            RouterMsg::TermExited(t, code) => self.terminal_exited(t, code),
            RouterMsg::Context(answer) => self.on_context(answer),
            RouterMsg::Git(done) => self.git_done(*done),
            RouterMsg::GitChanged(change) => self.git_changed(change),
            RouterMsg::GitAction(notice) => self.git_notice(*notice),
            RouterMsg::Agent(ev) => self.agent_event(ev),
            RouterMsg::HelperEnded(launch, end) => self.helper.ended(launch, end, self.now.at),
            RouterMsg::TermPanicked(t, what) => self.term_panicked(t, what),
            RouterMsg::KeeperLost => {
                self.crash_protection_ends(CrashProtectionOffView::KeeperLost);
            }
            RouterMsg::LateOrphan(orphan) => self.late_orphan(orphan),
            RouterMsg::Takeover(m) => self.takeover_msg(m),
        }
    }

    /// Executes effects in order; effects produced while doing so are appended. A terminal the model ended before its
    /// turn to start is not started. A start that fails drops its terminal; one reopened from Recently closed or
    /// restored puts its session back there ([`Model::drop_unstarted`]). A take-over that fails does the same, but
    /// records one in "Recovered" as one that exited ([`Model::failed_at_start`]): it has no saved session, even when
    /// the layouts name it in a tab the restore skipped. Views are sent once at the end.
    fn apply(&mut self, fx: Vec<Effect>) {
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

/// Seed for new workspace names: the start time's nanoseconds XOR the process id, so servers differ. Reads the
/// clock itself: it is entropy, not a time the router acts on, and it runs once, before the first turn.
#[allow(clippy::cast_possible_truncation)] // Only the low bits matter for a seed.
fn name_seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    nanos ^ u64::from(std::process::id())
}
