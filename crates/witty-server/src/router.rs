//! The router thread: sole owner of the domain [`Model`] and the terminal
//! handles. It applies client commands, executes the model's [`Effect`](witty_core::Effect)s,
//! publishes visibility for damage routing and sends workspace views, the
//! list of every workspace and the Overview.
//!
//! It never writes to a socket: everything for a client goes through that
//! client's `Outbox` (views and busy flags coalesced, the rest budgeted), so a
//! stuck client cannot stall it and one that stops reading is dropped. Nor does
//! it wait for a terminal's lock: what needs one runs on the asking window's
//! session (`crate::session`), and input is encoded without it.
//!
//! This file keeps the router's state and startup. `serve` runs the loop,
//! `dispatch` routes each message and `effects` applies the model's effects.
//! `attach` handles windows coming and going and `refresh` sends views.
//! `clipboard` sends OSC 52 writes, or holds them until consent or expiry.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use witty_core::{Model, WindowId};
use witty_protocol::CrashProtectionOffView;

mod agents;
mod attach;
mod clipboard;
#[cfg(test)]
mod clock_tests;
mod closing;
mod commands;
mod connections;
mod context;
mod crash_protection;
mod dispatch;
mod effects;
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
mod hosting;
mod inbox;
mod input;
#[cfg(test)]
mod installed_tests;
mod launch;
mod layout;
mod live_settings;
mod messages;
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
pub(crate) use dispatch::RouterMsg;
use held_presses::HeldPresses;
pub use inbox::RouterInbox;
pub use messages::ControlEvents;
use messages::{ControlSocket, Messages};
pub(crate) use moment::Moment;
pub(crate) use panics::panic_text;
// The tests drive the loop a turn at a time.
pub(crate) use messages::MessageViews;
#[cfg(test)]
use serve::{Turn, Wake};
pub(crate) use status::StatusBoard;
use status::StatusTracker;

use crate::helper::Helper;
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

/// Size of a new terminal until its client sends `Resize`.
const INITIAL_SIZE: (u16, u16) = (80, 24);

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
    clipboard: clipboard::Clipboard,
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
    hosting: hosting::Coordinator,
    /// New tabs waiting for their folder's repo.
    placement: Placement,
    /// The clock as the current loop turn read it. Only [`turn`](Self::turn)
    /// writes it; everything a turn calls reads it, so a turn has one `now`.
    now: Moment,
    /// Every live terminal's status, the clock it counts from and the poll.
    status: StatusTracker,
    scanner: Option<crate::installed::Scanner>,
    /// The agent host and the activity feed.
    agents: Agents,
    /// Messages between agents.
    messages: Messages,
    control: ControlSocket,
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
        // Before the store moves to the persist thread.
        let messages = match cfg.mailbox.load() {
            Ok(saved) => Messages::new(saved, cfg.settings.pause_after),
            Err(e) => {
                tracing::warn!(error = %e, "could not load the messages between agents; starting empty");
                Messages::unread(cfg.settings.pause_after)
            }
        };
        let context = cfg
            .context
            .start(Arc::new(ContextToRouter { tx: tx.clone() }));
        let persist = PersistWriter::spawn(cfg.store, cfg.layouts, cfg.mailbox, waits.store)
            .map_err(|source| ServerError::Thread {
                what: "persist",
                source,
            })?;
        // The settings are applied below, by `apply_settings` as on a reload:
        // until then the helper is not wanted, no terminal has a shell and
        // the status limits are the defaults.
        let helper = Helper::new(cfg.helper, tx.clone(), false, cfg.intervals.helper_window);
        let tx_takeover = tx.clone();
        let tx_scanner = tx.clone();
        let control = ControlSocket::new(Arc::clone(&cfg.agents), cfg.control_socket, &tx);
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
            git: git::Reads::new(cfg.git.as_ref(), &tx, cfg.intervals.git_read).map_err(
                |source| ServerError::Thread {
                    what: "git-read",
                    source,
                },
            )?,
            hosting: hosting::Coordinator::new(
                cfg.hosting_providers,
                cfg.hosting_prefs,
                cfg.git.clone(),
                &tx,
            )
            .map_err(|source| ServerError::Thread {
                what: "git-hosting",
                source,
            })?,
            scanner: None,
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
            clipboard: clipboard::Clipboard::default(),
            host_name: cfg.host_name,
            intervals: cfg.intervals,
            selection_limit: cfg.selection_limit,
            context: ContextLookups::new(context),
            placement: Placement::new(cfg.intervals.placement_wait),
            now,
            status: StatusTracker::new(now.at, cfg.intervals.busy_poll),
            agents: Agents::new(cfg.agents, cfg.hook_socket),
            messages,
            control,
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
        router.scanner = cfg.discovery.and_then(|d| d.start(tx_scanner));
        router.rescan_installed();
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
            // Before the restore starts new terminals, which can have the ids of saved ones.
            let running = r.terminals.orphan_ids();
            r.keep_message_terminals(&running);
            r.restore_layouts();
            // The saved agents are matched, so a caller is not taken for another.
            r.control.listen();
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
            r.messages.hold();
            r.begin_incoming(upgrade, plan);
            r.serve_loop()
        })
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
