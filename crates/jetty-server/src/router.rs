//! The router thread: sole owner of the domain [`Model`] and the terminal
//! handles. It applies client commands, executes the model's [`Effect`]s,
//! publishes visibility for damage routing and sends workspace views, the
//! list of every workspace and the Overview.
//!
//! It never writes to a socket: everything for a client goes through that
//! client's `Outbox` (views and busy flags coalesced, the rest budgeted), so a
//! stuck client cannot stall it and one that stops reading is dropped.

use std::collections::VecDeque;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, at, never, select};
use jetty_core::{
    ContextKey, ContextService, Effect, Model, TerminalContext, TerminalId, UnixSeconds, WindowId,
    WorkspaceId,
};
use jetty_protocol::{AttachTo, ClientMsg, MAX_WORKSPACE_TERMINALS, ServerMsg, WireName};

mod agents;
mod commands;
mod connections;
mod context;
mod end_workspace;
mod exit;
mod handoff;
mod held_presses;
mod inbox;
mod input;
mod launch;
mod layout;
mod live_settings;
mod moment;
mod observers;
mod overview;
mod overview_actions;
mod paced_refresh;
mod panics;
mod placement;
mod queries;
mod reattach;
mod rerun;
mod restore;
mod status;
mod tab_drop;
mod takeover;
mod terminals;
#[cfg(test)]
pub(crate) mod test_support;
mod view_pace;
mod windows;
mod workspaces;

use agents::Agents;
pub use agents::{AgentEvents, NoAgents};
use held_presses::HeldPresses;
pub use inbox::RouterInbox;
pub(crate) use moment::Moment;
use panics::contained;
pub(crate) use panics::panic_text;
pub(crate) use status::StatusBoard;
use status::StatusTracker;

use crate::client::ClientLink;
use crate::helper::{Helper, HelperEnd};
use crate::latency::KeyStamps;
use crate::layout_saver::{LayoutSaver, SAVE_DELAY};
use crate::listener::{ListenPlan, Listening};
use crate::persist::PersistWriter;
use crate::view::{StatusParts, ViewInputs, tab_title, terminal_cwd, workspace_view};
use crate::{Intervals, LiveSettings, ServerConfig, ServerError};
use connections::{Connection, Connections, Role, Shows, VisibilityChange};
use context::ContextToRouter;
use jetty_protocol::convert::session_views;
use launch::{model_launch, path_of};
use overview::Overview;
use placement::Placement;
use queries::LinkLookup;
use tab_drop::TabDrop;
use takeover::Takeover;
pub(crate) use takeover::TakeoverMsg;
use terminals::{Shells, Terminals};
use view_pace::{ViewCause, ViewPace};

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
    Context(ContextKey, TerminalContext),
    /// An event from the agent host.
    Agent(jetty_core::AgentEvent),
    /// The tray helper process of a launch ended.
    HelperEnded(u64, HelperEnd),
    /// Work on a terminal off the router thread panicked (a session's
    /// snapshot or query; the `&'static str` says which): the terminal is
    /// stopped as after a router-side panic (see `panics`).
    TermPanicked(TerminalId, &'static str),
    /// The keeper is gone while the server runs (see `crate::keeper`).
    KeeperLost,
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

/// What a loop turn of the router came to.
enum Turn {
    Continue,
    Exit,
    /// The upgrade released everything to the newer build's server.
    HandedOver,
    /// As an upgrade's new server, it gave up.
    Aborted,
}

/// Why the router's wait ended.
enum Wake {
    Msg(RouterMsg),
    /// A timer is due (or nothing happened).
    Timeout,
    /// End everything and exit.
    Shutdown,
    /// A changed `config.toml` arrived.
    Live(LiveSettings),
    /// The live settings channel's sender is gone.
    LiveGone,
    /// The shutdown channel's sender is gone.
    ShutdownGone,
}

pub(crate) struct Router {
    /// The listener, from [`run`](Self::run) until the router decides to
    /// exit (see `exit`). Declared first, so a router dropped without that
    /// stop (a panic escaped `run`) stops listening before anything else
    /// drops: the store's writer waits for its last save.
    listening: Option<Listening>,
    model: Model,
    persist: PersistWriter,
    /// When the workspace layouts are saved (ADR-0034).
    layouts: LayoutSaver,
    /// The layouts loaded at start, restored when the router starts.
    to_restore: Option<jetty_core::SavedLayout>,
    /// Every terminal, and what is kept per terminal.
    terminals: Terminals,
    /// Every window, empty window and tray helper, and what was last sent to
    /// whom.
    connections: Connections,
    /// Whether the Overview is to be published, how often output may publish
    /// it, and its cut warnings.
    overview: Overview,
    /// Everything is ending (Quit All, a shutdown, a panic): an empty window
    /// no longer keeps the server (`keeping_alive`).
    ending: bool,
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
    /// Resolves terminals' contexts off this thread; answers come back as
    /// [`RouterMsg::Context`].
    context: Box<dyn ContextService>,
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
    /// After an upgrade that kept the layout, the wait of a plain attach for the relaunched windows (see
    /// `reattach`).
    reattach: Option<reattach::Reattach>,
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
        let to_restore = cfg.layouts.load().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "could not load the workspace layouts; restoring none");
            jetty_core::SavedLayout::default()
        });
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
            layouts: LayoutSaver::new(SAVE_DELAY),
            to_restore: Some(to_restore),
            terminals: Terminals::new(cfg.spawner, cfg.keeper, shells, tx),
            connections: Connections::new(cfg.intervals.close_grace),
            overview: Overview::new(cfg.intervals.view_pace),
            ending: false,
            left_to_keeper: false,
            rx,
            shutdown,
            live: cfg.live,
            no_client_until: now.at.checked_add(waits.no_client),
            tab_drop: TabDrop::new(cfg.intervals.drop_claim),
            host_name: cfg.host_name,
            intervals: cfg.intervals,
            selection_limit: cfg.selection_limit,
            context,
            placement: Placement::new(cfg.intervals.placement_wait),
            now,
            status: StatusTracker::new(now.at, cfg.intervals.busy_poll),
            agents: Agents::new(cfg.agents, cfg.hook_socket),
            helper,
            latency,
            held_presses: HeldPresses::default(),
            welcomed_wait: waits.handshake,
            links: LinkLookup::new(
                jetty_platform::home_dir().and_then(|p| p.into_os_string().into_string().ok()),
            ),
            view_pace: ViewPace::new(cfg.intervals.view_pace),
            takeover: Takeover::new(tx_takeover, cfg.locks, cfg.layout_codec, cfg.takeover_hold),
            reattach: None,
        };
        router.apply_settings(cfg.settings);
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
    /// [`RouterEnd::HandedOver`] at once, dropping nothing.
    pub(crate) fn run(mut self, listening: Listening) -> RouterEnd {
        let _span = tracing::info_span!("router").entered();
        self.listening = Some(listening);
        self.tell_keeper_what_it_can_hand_over();
        // Before the restore, which places them, and before any window is served.
        self.take_orphans();
        self.restore_layouts();
        self.serve()
    }

    /// Takes over from an older build's server as `upgrade` says, starting to
    /// listen with `plan` once it has (see `takeover`), then serves as
    /// [`run`](Self::run) does. Returns [`RouterEnd::Aborted`] at once,
    /// dropping nothing, when it does not take over.
    pub(crate) fn run_takeover(mut self, upgrade: crate::Upgrade, plan: ListenPlan) -> RouterEnd {
        let _span = tracing::info_span!("router").entered();
        // The layouts come from the older server, or from disk once it refused to send them.
        self.to_restore = None;
        self.begin_incoming(upgrade, plan);
        self.serve()
    }

    /// The loop of [`run`](Self::run) and [`run_takeover`](Self::run_takeover).
    fn serve(mut self) -> RouterEnd {
        let mut next_poll = self.status.next_poll_after(self.now.at);
        let mut end = loop {
            if self.takeover.aborted() {
                break RouterEnd::Aborted;
            }
            let wake = self.next(next_poll);
            // The turn's one clock reading, taken as the wait ends.
            let now = Moment::read();
            let mut blame = None;
            // Going on after a panic is safe only when it is blamed on a
            // terminal the router holds (`contain`): that terminal is killed
            // and its events dropped, and its exit then clears what the model
            // holds for it; the emulator lock is a `parking_lot` mutex, which
            // unlocks on unwind and does not poison. Any other panic ends
            // everything, reading the model only to record and close it.
            let turn = panic::catch_unwind(AssertUnwindSafe(|| {
                self.turn(wake, now, &mut blame, &mut next_poll)
            }));
            match turn {
                Ok(Turn::Continue) => {}
                Ok(Turn::Exit) => break RouterEnd::Clean,
                Ok(Turn::HandedOver) => break RouterEnd::HandedOver,
                Ok(Turn::Aborted) => break RouterEnd::Aborted,
                // Past `Ready` everything is the new server's: nothing here may end it, panic or not.
                Err(_) if self.takeover.handed_over() => {
                    tracing::error!("a panic while handing over; exiting as handed over");
                    break RouterEnd::HandedOver;
                }
                // Before it took over, the terminals built are the older server's: none may end.
                Err(_) if self.takeover.is_incoming() => {
                    contained("giving up the takeover after a panic", || {
                        self.abort_incoming("this server panicked");
                    });
                    break RouterEnd::Aborted;
                }
                Err(p) => {
                    if !self.after_panic(blame, &*p) {
                        break RouterEnd::Panicked;
                    }
                }
            }
        };
        if matches!(end, RouterEnd::HandedOver | RouterEnd::Aborted) {
            // The terminals, the listeners and the locks are another server's now (the newer build's, or the older
            // build's again after an aborted takeover): nothing here may end, close or save anything on the way out.
            // Dropping a terminal's handle would hang its program up, a listener's drop would remove the socket
            // file, and the writer would save. So nothing of the router is dropped: the process exits next
            // (`Served::HandedOver` or `Served::Aborted`), which closes this process's copies only.
            std::mem::forget(self);
            return end;
        }
        if self.left_to_keeper {
            // As after a crash: no window is told it closed, and nothing new
            // is saved. Only the saves queued before the panic are waited for
            // (bounded): they were true.
            panics::contained("waiting for the last save", || self.persist.finish());
            return RouterEnd::LeftToKeeper;
        }
        if !self.finish_exit() {
            end = RouterEnd::Panicked;
        }
        end
    }

    /// One loop turn: handles `wake`, lets go of the connections whose queue
    /// refused a message ([`drop_overflowed`](Self::drop_overflowed)), then
    /// runs the timers and sends the paced views whose interval ended
    /// ([`flush_views`](Self::flush_views)). While a message is handled,
    /// `blame` names the terminal a panic would be blamed on.
    fn turn(
        &mut self,
        wake: Wake,
        now: Moment,
        blame: &mut Option<panics::Blame>,
        next_poll: &mut Instant,
    ) -> Turn {
        self.now = now;
        match wake {
            Wake::Msg(m) => {
                *blame = panics::blamed(&m);
                if self.dropped(*blame) {
                    self.discard(&m);
                } else {
                    self.handle(m);
                }
                *blame = None;
            }
            Wake::Live(s) => self.apply_live(s),
            // A disconnected channel is ready on every wait: stop watching it.
            Wake::LiveGone => self.live = never(),
            Wake::Timeout => {}
            Wake::ShutdownGone => {
                // Nobody can signal any more: stop watching (a
                // disconnected channel is ready on every wait).
                self.shutdown = never();
            }
            Wake::Shutdown => {
                // Taking over from an older server, this server gives up (the terminals are the older one's), unless
                // the older one released everything: then it stops once it listens (see `takeover`'s `new`).
                if !self.takeover.is_incoming() {
                    return self.stop_for_restart();
                }
                if !self.keep_stop() {
                    self.abort_incoming("this server was asked to stop");
                    return Turn::Aborted;
                }
            }
        }
        if self.takeover.handed_over() {
            return Turn::HandedOver;
        }
        if self.takeover.take_stop_due() {
            return self.stop_for_restart();
        }
        // The one point a turn lets overflowed connections go: after the
        // message, before the timers (see `connections`).
        self.drop_overflowed();
        self.expire_takeover();
        self.expire_incoming();
        if self.takeover.aborted() {
            return Turn::Aborted;
        }
        self.expire_drop();
        self.settle_reattach();
        // A tab waiting for its placement waits out an upgrade too, and an abort's replay (see `takeover`).
        let serving = !self.takeover.is_active() && !self.takeover.replaying();
        if serving {
            self.expire_placements();
        }
        self.service_reruns();
        self.save_layouts_if_due();
        // After the message and the timers above, any of which can move a
        // terminal out of a window's reach (an expired tab drop, for one).
        // Not while an upgrade runs: written after the old server waited for
        // its writers, a release could still wait in one when it exits; those
        // owed as the upgrade began were written before that wait. After an
        // abort, once what it held is replayed.
        if serving {
            self.release_lost_presses();
        }
        self.tick_status();
        if let Some(next) = self.status.poll_due(now.at, *next_poll) {
            self.poll_status();
            self.poll_busy_all();
            self.observe_unshown_cwds();
            *next_poll = next;
        }
        // After the timers, whose views carry a pending view early; before the Overview, which a flushed view marks.
        self.flush_views();
        // `publish_overview` takes the marks, so read them first: attention and
        // status changes set one, and they are what the count follows. Either
        // mark counts, so an Overview waiting for its interval does not hold
        // the count back.
        let stale = self.overview.is_stale();
        self.publish_overview();
        if stale {
            self.publish_needs_you();
        }
        // An upgrade under way decides when this server ends: the new server holds copies of its listeners.
        if self.takeover.is_active() {
            return Turn::Continue;
        }
        if self.connections.had_client() && self.nothing_left() {
            tracing::info!("no terminals and no windows left; exiting");
            return Turn::Exit;
        }
        if self.nobody_came() {
            tracing::info!("no client came; exiting");
            return Turn::Exit;
        }
        Turn::Continue
    }

    /// `SIGTERM`: an upgrade under way ends first (its new server exits, and the terminals are this server's again;
    /// what it held is not served: nothing is written or started on the way out), then every terminal ends, the
    /// layouts kept (`end_for_restart`), and the router exits.
    fn stop_for_restart(&mut self) -> Turn {
        self.abort_takeover_for_stop("this server was asked to stop");
        tracing::info!("shutdown requested; ending everything, keeping the layouts");
        let fx = self.end_for_restart();
        self.apply(fx);
        Turn::Exit
    }

    /// Waits for the next message, the shutdown signal, or (with clients
    /// attached, tabs waiting for placement or terminals alive) the next
    /// timer; with none of those, the end of the wait for a first client. A
    /// connection marked overflowed after this turn's detach point makes the
    /// next turn a timer turn at once, without waiting or taking a message,
    /// so its point lets that connection go before any message is handled.
    ///
    /// What an aborted upgrade replays comes before the inbox, one message a
    /// turn (see `takeover`).
    ///
    /// A closed inbox cannot happen (the router holds senders of its own
    /// inbox); it takes the shutdown path.
    fn next(&mut self, next_poll: Instant) -> Wake {
        // Not a `select!`: it takes a ready message as readily as a ready
        // timer, and that message would be handled before the point.
        if self.connections.has_overflowed() {
            return Wake::Timeout;
        }
        if let Some(m) = self.takeover.next_replayed() {
            return Wake::Msg(m);
        }
        let until = if self.idle() {
            self.no_client_wait()
        } else {
            Some(self.next_wake(next_poll))
        };
        let Some(until) = until else {
            return select! {
                recv(self.rx) -> m => m.map_or(Wake::Shutdown, Wake::Msg),
                recv(self.shutdown) -> s => s.map_or(Wake::ShutdownGone, |()| Wake::Shutdown),
                recv(self.live) -> s => s.map_or(Wake::LiveGone, Wake::Live),
            };
        };
        select! {
            recv(self.rx) -> m => m.map_or(Wake::Shutdown, Wake::Msg),
            recv(self.shutdown) -> s => s.map_or(Wake::ShutdownGone, |()| Wake::Shutdown),
            recv(self.live) -> s => s.map_or(Wake::LiveGone, Wake::Live),
            // A timer channel, so the wait reads no clock of its own.
            recv(at(until)) -> _ => Wake::Timeout,
        }
    }

    /// Nothing for the router to wake for but a message, the shutdown or the
    /// wait for a first client: no window, no tab waiting for placement, no
    /// terminal, no save, no Overview waiting for its interval, no upgrade
    /// waiting on the new server and no wait for the relaunched windows.
    fn idle(&self) -> bool {
        !self.connections.has_windows()
            && self.placement.is_empty()
            && self.terminals.is_empty()
            && self.layouts.deadline().is_none()
            && self.overview.deadline().is_none()
            && self.takeover.deadline().is_none()
            && self.reattach.is_none()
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
            RouterMsg::Context(key, ctx) => self.on_context(key, ctx),
            RouterMsg::Agent(ev) => self.agent_event(ev),
            RouterMsg::HelperEnded(launch, end) => self.helper.ended(launch, end, self.now.at),
            RouterMsg::TermPanicked(t, what) => self.term_panicked(t, what),
            RouterMsg::KeeperLost => self.keeper_lost(),
            RouterMsg::Takeover(m) => self.takeover_msg(m),
        }
    }

    /// The keeper is gone: terminals no longer outlive a crash. Every window open
    /// now is told once; a window that opens later is not (no notice is kept for later windows). The adapter
    /// logged it.
    fn keeper_lost(&mut self) {
        self.connections
            .broadcast(&ServerMsg::notice(crate::KEEPER_LOST_NOTICE));
    }

    fn attach(&mut self, link: ClientLink) {
        // A window that comes while an upgrade runs is answered once it ends (see `takeover`).
        let Some(mut link) = self.takeover.hold_attach(link) else {
            return;
        };
        // Every window says which session bus it lives on, whether or not a window carries its request out.
        if link.attach != AttachTo::Tray {
            self.helper
                .session_bus_seen(self.now.at, link.session_bus.as_deref());
        }
        if let AttachTo::Handoff {
            request,
            activation_token,
        } = &link.attach
        {
            let request = *request;
            // A launch in single window mode: the window used most recently
            // carries it out; with no window open it attaches as asked.
            if let Some(target) = self.connections.last_focused_window() {
                let token = activation_token.clone();
                self.hand_off(target, request, token, link);
                return;
            }
            link.attach = request.attach_to();
        }
        // After an upgrade, a plain attach waits for the relaunched windows (see `reattach`).
        let Some(link) = self.hold_for_reattach(link) else {
            return;
        };
        self.attach_as_asked(link);
    }

    /// A window that waited for an upgrade or for the relaunched windows attaches: as asked, unless an upgrade under
    /// way holds it again.
    fn attach_released(&mut self, link: ClientLink) {
        if let Some(link) = self.takeover.hold_attach(link) {
            self.attach_as_asked(link);
        }
    }

    /// Attaches `link` as its `attach` asks, a handoff already resolved: to a workspace, a new one, the Overview or
    /// the tray, or as `AttachTo::Default` does.
    fn attach_as_asked(&mut self, link: ClientLink) {
        let w = link.window;
        let launch = link.launch.as_deref().map_or_default(model_launch);
        let launch_path = link.launch.as_deref().and_then(path_of);
        let mut notice = None;
        let attached = match &link.attach {
            AttachTo::Workspace(id) => {
                let id = WorkspaceId::from(id.0);
                self.model.attach_window_to(w, id).map(|fx| (id, fx))
            }
            AttachTo::NewWorkspace { cwd_from, name } => {
                let cwd = self.new_workspace_cwd(link.launch.as_deref(), *cwd_from);
                self.new_named_workspace(name.as_deref(), |m| {
                    m.attach_window_to_new(w, cwd, launch)
                })
            }
            AttachTo::Overview | AttachTo::Tray => {
                self.attach_observer(link);
                return;
            }
            // A handoff with no window to carry it out was turned into the attach it asks for above.
            AttachTo::Default | AttachTo::Handoff { .. } => self
                .attach_default(w, launch_path, launch)
                .map(|(ws, fx, said)| {
                    notice = said;
                    (ws, fx)
                }),
        };
        // A new connection's window id is fresh, so only a workspace shown elsewhere or gone is refused here.
        let Some((ws, fx)) = attached else {
            tracing::info!(window = w.get(), attach = ?link.attach, "attach refused");
            self.connections.refuse(w, link);
            return;
        };
        self.register_client(w, link, ws, fx);
        if let Some(text) = notice {
            self.connections.send(w, ServerMsg::notice(text));
        }
    }

    /// Registers window `w`, which the model shows `ws` in, and welcomes it
    /// ([`window_attached`](Self::window_attached)).
    fn register_client(&mut self, w: WindowId, link: ClientLink, ws: WorkspaceId, fx: Vec<Effect>) {
        let role = Role::Window(Shows::new(ws, false));
        self.connections.insert(w, Connection::new(link, role));
        self.window_attached(w, ws, fx);
    }

    /// Window `w` now shows `ws` (it attached, or an empty window chose it):
    /// applies `fx` and gives it what a window gets on attach: the workspace
    /// list, Recently closed, busy flags and a held desktop hint.
    fn window_attached(&mut self, w: WindowId, ws: WorkspaceId, fx: Vec<Effect>) {
        tracing::info!(window = w.get(), workspace = ws.get(), "client attached");
        self.helper.window_attached(self.now.at);
        self.apply(fx);
        self.give_workspaces(w);
        self.give_needs_you(w);
        let closed = session_views(self.model.recently_closed());
        self.connections.send(w, ServerMsg::ClosedSessions(closed));
        self.poll_busy(w);
        self.connections.give_held_hint(w);
        self.connections.give_jetty_mode(w);
    }

    /// The client left (`Detach` or connection end), or the router lets it
    /// go after its queue refused a message: its workspace stays. An empty
    /// window or the tray is just forgotten.
    fn detach(&mut self, w: WindowId) {
        // What it sent during an upgrade goes with it (see `takeover`), and an attach that waited (`reattach`).
        self.takeover.forget_window(w);
        self.forget_reattach_window(w);
        self.let_go(w, false);
    }

    /// Lets connection `w` go, marked overflowed or not; `goodbye` when it
    /// said `Detach` first.
    fn let_go(&mut self, w: WindowId, goodbye: bool) {
        let Some(c) = self.connections.any(w) else {
            return;
        };
        let Some(terms) = c.shows().map(|s| s.terms.clone()) else {
            if let Some(c) = self.connections.remove(w) {
                self.forget_connection(w, &c);
                c.link.hangup.shutdown();
                // A focused empty window may have been looking at its preview.
                self.overview.mark_stale();
                tracing::info!(window = w.get(), goodbye, "observer removed");
            }
            return;
        };
        self.cancel_drop_from(w);
        // The terminals stay unobserved while detached: note their folders now.
        self.observe_cwds(&terms);
        if self.remove_client(w) {
            self.model.detach_window(w, self.now.unix);
            // The workspace is detached now: other windows' lists and the Overview show it so.
            self.overview.mark_stale();
            self.publish_workspaces();
        }
    }

    /// Forgets a window, marked overflowed or not, and cuts its connection.
    /// Returns whether it existed.
    fn remove_client(&mut self, w: WindowId) -> bool {
        let Some(c) = self.connections.remove(w) else {
            return false;
        };
        self.forget_connection(w, &c);
        // Also unblocks a session thread stuck writing to a client that
        // stopped reading.
        c.link.hangup.shutdown();
        tracing::info!(window = w.get(), "client removed");
        true
    }

    /// Closes a client's window on purpose: tells it so, after everything
    /// already queued for it, and lets its session end the connection.
    fn close_window(&mut self, w: WindowId) {
        let Some(c) = self.connections.take_window(w) else {
            return;
        };
        self.forget_connection(w, &c);
        self.connections.close(w, c.link, ServerMsg::WindowClosed);
    }

    /// Connection `w`, just forgotten, shows nothing any more: its damage
    /// routing stops, the status board learns what it no longer shows and a
    /// view waiting for its interval is dropped.
    fn forget_connection(&mut self, w: WindowId, c: &Connection) {
        self.view_pace.forget(w);
        self.terminals.stop_streaming(&c.link.damage, c.streamed());
        let elsewhere = self.connections.shown_elsewhere(w);
        self.status
            .publish_visibility(elsewhere, (c.shown(), &[]), self.now.at);
    }

    /// The turn's detach point: lets every connection marked overflowed go,
    /// in the order they were marked, until none is left (letting one go
    /// sends to others, which may mark them).
    fn drop_overflowed(&mut self) {
        loop {
            let marked = self.connections.take_overflowed();
            if marked.is_empty() {
                return;
            }
            for w in marked {
                tracing::warn!(
                    window = w.get(),
                    "client's queue refused a message (over budget or session ended); dropping it"
                );
                if self
                    .connections
                    .any(w)
                    .is_some_and(|c| matches!(c.role, Role::Tray))
                {
                    self.helper.connection_dropped();
                }
                self.detach(w);
            }
        }
    }

    /// Executes effects in order; effects produced while doing so (a failed
    /// spawn ends its terminal) are appended. Views are sent once at the end.
    fn apply(&mut self, fx: Vec<Effect>) {
        self.overview.mark_stale();
        let mut queue: VecDeque<Effect> = fx.into();
        let mut changed: Vec<WorkspaceId> = Vec::new();
        let mut persisted = false;
        while let Some(effect) = queue.pop_front() {
            match effect {
                // While an upgrade runs nothing starts a terminal, whatever asks (a tab placed late, a workspace
                // kept open): one started now would be missing from what the new server takes over, and read by
                // both servers after the handover. It is refused, as a spawn that failed.
                Effect::SpawnTerminal { id, .. } if self.takeover.is_active() => {
                    tracing::warn!(
                        terminal = id.get(),
                        "a terminal would start during an upgrade; refused"
                    );
                    queue.extend(self.model.terminal_exited(id, self.now.unix));
                }
                Effect::SpawnTerminal { id, cwd, launch } => {
                    self.track_status(id);
                    match self.spawn(id, cwd.as_deref(), &launch) {
                        Ok(()) => {
                            self.locate_terminal(id);
                            self.agent_terminal_started(id, cwd.as_deref());
                        }
                        Err(e) => {
                            self.untrack_status(id);
                            tracing::error!(terminal = id.get(), error = %e, "could not start terminal");
                            self.connections.broadcast(&ServerMsg::notice(format!(
                                "Could not start a terminal: {e}"
                            )));
                            queue.extend(self.model.terminal_exited(id, self.now.unix));
                        }
                    }
                }
                Effect::AdoptTerminal { id } => {
                    self.track_status(id);
                    match self.adopt(id) {
                        Ok(()) => {
                            self.locate_terminal(id);
                            let cwd = self.known_cwd(id);
                            self.agent_terminal_started(id, cwd.as_deref());
                        }
                        Err(e) => {
                            self.untrack_status(id);
                            tracing::warn!(
                                terminal = id.get(),
                                error = %e,
                                "could not take over a terminal; closed it in the keeper"
                            );
                            queue.extend(self.model.terminal_exited(id, self.now.unix));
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
            }
        }
        for ws in changed {
            self.refresh(ws);
        }
        if persisted {
            let msg = ServerMsg::ClosedSessions(session_views(self.model.recently_closed()));
            self.connections.broadcast(&msg);
            self.connections.tell_observers(&msg);
        }
        self.publish_workspaces();
    }

    /// Sends workspace `ws`'s view to the client showing it and updates what
    /// that client sees. A workspace removed meanwhile is skipped.
    fn refresh(&mut self, ws: WorkspaceId) {
        self.refresh_by(ws, ViewCause::Immediate);
    }

    /// [`refresh`](Self::refresh) for a view `cause`d: one caused by
    /// terminal output marks the Overview stale from output, so it is paced
    /// as the view is.
    fn refresh_by(&mut self, ws: WorkspaceId, cause: ViewCause) {
        // Titles that follow a folder change through here without `apply`.
        self.overview.mark_stale_by(cause);
        let Some(wk) = self.model.workspace(ws) else {
            return;
        };
        let Some(w) = wk.shown_in else {
            return;
        };
        // The active tab's terminals, plus the scratch while it is shown.
        let mut visible = wk
            .tabs
            .get(wk.active_tab)
            .map_or_default(|t| t.layout.terminals());
        visible.extend(wk.scratch.iter().filter(|s| s.shown).map(|s| s.terminal));
        let Some(s) = self.connections.shows(w) else {
            return;
        };
        let reshown = visible != s.visible();
        self.connections.set_visible(w, visible);
        let change = self.connections.sync_visibility(w);
        // Before the view, so a status timer this lets fire is in it.
        self.publish_shown(w, &change);
        // Before the view too: a terminal the view drops but the window
        // still previews is not consumed by it once the view can be written
        // (see `Terminals::route`).
        self.route_damage(w, &change);
        let (Some(wk), Some(c)) = (self.model.workspace(ws), self.connections.get_mut(w)) else {
            self.show_streamed(w, &change);
            return;
        };
        let Connection {
            link,
            role: Role::Window(s),
            ..
        } = c
        else {
            self.show_streamed(w, &change);
            return;
        };
        let terminals = &self.terminals;
        let inputs = ViewInputs {
            cwd_of: &|t| terminals.cwd(t),
            status: self.status.board(),
        };
        let view = workspace_view(wk, &self.model, &inputs);
        s.titles = view.tabs.iter().map(|t| t.title.clone()).collect();
        s.sent_status = StatusParts::of(&view);
        link.out.msg(ServerMsg::Workspace(view));
        let terms = wk.terminals();
        let entered: Vec<TerminalId> = terms
            .iter()
            .filter(|t| !s.terms.contains(t))
            .copied()
            .collect();
        s.terms = terms;
        self.view_sent(w);
        self.show_streamed(w, &change);
        // After the view, so the window knows the terminals first (and
        // before their first full update).
        self.terminals_entered(w, &entered);
        if reshown {
            self.poll_busy(w);
        }
    }

    /// Tells the status engines what connection `w` stopped and started
    /// counting as shown (see `connections::shown_set`).
    fn publish_shown(&mut self, w: WindowId, change: &VisibilityChange) {
        let elsewhere = self.connections.shown_elsewhere(w);
        let sets = (&change.old.shown[..], &change.new.shown[..]);
        self.status.publish_visibility(elsewhere, sets, self.now.at);
    }

    /// Makes connection `w`'s session stream what `change` gives, with its
    /// preview only (when only previewed) in full (see
    /// `connections::streamed_set`). Statuses are the caller's
    /// ([`publish_shown`](Self::publish_shown)).
    fn stream(&self, w: WindowId, change: &VisibilityChange) {
        self.route_damage(w, change);
        self.show_streamed(w, change);
    }

    /// The damage routing half of [`stream`](Self::stream)
    /// (`Terminals::route`).
    fn route_damage(&self, w: WindowId, change: &VisibilityChange) {
        if !change.restreams() {
            return;
        }
        let Some(c) = self.connections.get(w) else {
            return;
        };
        self.terminals.route(
            &c.link,
            (&change.old.streamed, &change.new.streamed),
            change.new.preview_only,
        );
    }

    /// The session half of [`stream`](Self::stream) (`Terminals::show`),
    /// after [`route_damage`](Self::route_damage).
    fn show_streamed(&self, w: WindowId, change: &VisibilityChange) {
        if !change.restreams() {
            return;
        }
        let Some(c) = self.connections.get(w) else {
            return;
        };
        self.terminals.show(&c.link, &change.new.streamed);
    }

    /// Sends `ForegroundBusy` for every terminal in client `w`'s workspace
    /// (all tabs, so closing a background tab can ask first) whose state
    /// changed or was never sent. A window whose queue refuses one is marked
    /// overflowed.
    fn poll_busy(&mut self, w: WindowId) {
        let Some(Connection {
            link,
            role: Role::Window(s),
            ..
        }) = self.connections.get_mut(w)
        else {
            return;
        };
        let mut overflowed = false;
        for t in &s.terms {
            let Some(h) = self.terminals.get(*t) else {
                continue;
            };
            let shell = self.status.board().shell_in_foreground(*t, h);
            let busy = !shell;
            if s.busy.insert(*t, busy) != Some(busy) {
                let msg = ServerMsg::ForegroundBusy {
                    term: (*t).into(),
                    busy,
                };
                if !link.out.msg(msg) {
                    overflowed = true;
                    break;
                }
            }
        }
        let terms = &s.terms;
        s.busy.retain(|t, _| terms.contains(t));
        link.out.retain_busy(terms);
        if overflowed {
            self.connections.mark_overflowed(w);
        }
    }

    /// Every `busy_poll`: busy flags, and tab titles that follow a folder
    /// only the OS knows (a shell without OSC 7 changing directory).
    fn poll_busy_all(&mut self) {
        for w in self.connections.window_ids() {
            self.poll_busy(w);
            // One `/proc` read per terminal not reporting OSC 7, per poll.
            let terms = self.connections.terms_of(w);
            self.observe_cwds(&terms);
            if self.titles_changed(w)
                && let Some(ws) = self.connections.workspace_of(w)
            {
                self.refresh(ws);
            }
        }
    }

    /// Whether client `w`'s tab titles differ from the last view it was sent.
    fn titles_changed(&self, w: WindowId) -> bool {
        let Some(c) = self.connections.shows(w) else {
            return false;
        };
        let Some(wk) = self.model.workspace(c.workspace) else {
            return false;
        };
        let cwd_of = |t| self.io_cwd(t);
        let inputs = ViewInputs {
            cwd_of: &cwd_of,
            status: self.status.board(),
        };
        // As the view sends them: at most `MAX_WORKSPACE_TERMINALS` tabs, each title cut.
        wk.tabs.len().min(MAX_WORKSPACE_TERMINALS) != c.titles.len()
            || wk
                .tabs
                .iter()
                .zip(&c.titles)
                .any(|(tab, sent)| WireName::cut(tab_title(tab, &self.model, &inputs)) != *sent)
    }

    /// The folder the OS reports for terminal `t`.
    fn io_cwd(&self, t: TerminalId) -> Option<String> {
        self.terminals.cwd(t)
    }

    /// The folder known for terminal `t`: reported by its shell (OSC 7),
    /// else as the OS reports it now, else as last observed.
    fn known_cwd(&self, t: TerminalId) -> Option<String> {
        terminal_cwd(t, &self.model, &|t| self.io_cwd(t))
    }

    /// Records the folders the OS reports for `ts` (one `/proc` read each),
    /// so titles, Recently closed records and reopening have a folder even
    /// when the shell reports none. A reported folder is never replaced. A
    /// changed folder is located again.
    fn observe_cwds(&mut self, ts: &[TerminalId]) {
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
    fn record_scratch_cwd_if_emptied(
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

/// Seed for new workspace names: the start time's nanoseconds XOR the process id, so servers differ. Reads the
/// clock itself: it is entropy, not a time the router acts on, and it runs once, before the first turn.
#[allow(clippy::cast_possible_truncation)] // Only the low bits matter for a seed.
fn name_seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    nanos ^ u64::from(std::process::id())
}
