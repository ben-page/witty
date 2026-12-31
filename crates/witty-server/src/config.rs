//! What the server needs from its composition root ([`ServerConfig`]), the
//! settings it applies at start and on each reload of `config.toml`
//! ([`LiveSettings`]), the exit path's waits, and the stand-ins for the
//! services a test or tool does without.

use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Receiver;
use witty_agents::AgentService;
use witty_core::messaging::{DEFAULT_PAUSE_AFTER, SavedMailbox};
use witty_core::{
    ContextFolder, ContextKey, ContextService, ContextSink, ContextSpawner, LayoutCodec,
    LayoutStore, MailboxStore, ProgramProvider, SavedLayout, SessionStore, StatusThresholds,
    StoreError, TerminalId,
};
use witty_protocol::CrashProtectionOffView;
use witty_pty::IntegrationDir;
use witty_term::ports::{EmulatorSettings, TerminalSpawner};

use crate::router::{NoAgents, RouterInbox};
use crate::{
    HANDSHAKE_TIMEOUT, HelperLauncher, Intervals, MAX_SELECTION_BYTES, NoKeeper, QueueBudget,
    STORE_WAIT, TerminalKeeper,
};

/// What the server needs from its composition root.
pub struct ServerConfig {
    /// The settings `config.toml` gives, as at start; a reload (`live`)
    /// replaces them.
    pub settings: LiveSettings,
    /// Where Recently closed is persisted.
    pub store: Box<dyn SessionStore>,
    /// Where the workspace layouts are saved, and restored from at start (ADR-0034).
    pub layouts: Box<dyn LayoutStore>,
    /// Where the messages between agents are saved (ADR-0022); [`NoMailbox`] for none.
    pub mailbox: Box<dyn MailboxStore>,
    /// Starts terminals.
    pub spawner: Arc<dyn TerminalSpawner>,
    /// What one client may have queued before it is dropped
    /// (`QueueBudget::default()` in production).
    pub queue_budget: QueueBudget,
    /// The installed shell integration scripts; `None` when they could not
    /// be installed (shells then start without them).
    pub integration_dir: Option<IntegrationDir>,
    /// This machine's host name ([`witty_platform::host_name`] in
    /// production): a folder a shell reports (OSC 7) from any other host,
    /// such as a shell over ssh, is not taken as the terminal's folder.
    /// `None` takes only an empty host and `localhost`.
    pub host_name: Option<String>,
    /// The router's time limits ([`Intervals::default`] in production).
    pub intervals: Intervals,
    /// The exit path's waits ([`ExitWaits::default`] in production; a test
    /// holds a server in its exit with a long store wait).
    pub exit_waits: ExitWaits,
    /// Longest selection (bytes) answered in full; a longer one is answered
    /// empty with a notice. Production: [`MAX_SELECTION_BYTES`]. Tests set a
    /// small one, since filling a real 63 MiB takes gigabytes of cells.
    pub selection_limit: usize,
    /// Resolves terminals' contexts; [`NoContext`] for none.
    pub context: Box<dyn ContextSpawner>,
    /// Say where a terminal's front program works, such as an ssh host; the first that recognises it answers. With
    /// none, no program is read.
    pub programs: Vec<Box<dyn ProgramProvider>>,
    /// Explicit reads for Git tabs, independent of the terminal context service.
    pub git: Option<Arc<dyn witty_core::git::Reader>>,
    /// Git hosting provider adapters (`gh`, `glab`, etc.), independent of local Git workers.
    pub hosting_providers: Vec<Arc<dyn witty_core::hosting::HostingProvider>>,
    /// Non-secret hosting preferences store (`hosting-prefs.json`).
    pub hosting_prefs: Option<Arc<dyn witty_core::hosting::HostingPrefsStore>>,
    /// Profile discovery at startup and on request. A test can omit it.
    pub discovery: Option<crate::Discovery>,
    /// The agent host ([`NoAgents`] for none).
    pub agents: Arc<dyn AgentService>,
    /// The router's inbox. The composition root makes it before the agent
    /// host and gives the host its [`agent_events`](RouterInbox::agent_events).
    pub inbox: RouterInbox,
    /// The agent hook socket's path, given to every terminal as
    /// `WITTY_HOOK_SOCKET`; `None` when there is none (the variable is then
    /// set empty, so one inherited from the server's environment never
    /// leaks through).
    pub hook_socket: Option<String>,
    /// Where agents' calls are taken, by [`agents`](Self::agents), once this server serves; `None` for nowhere. An
    /// upgrade does not hand it over: the new server binds it after the older one let go of it.
    pub control_socket: Option<PathBuf>,
    /// Starts the tray helper once the first window with a workspace
    /// attaches, and again when it leaves unannounced (bounded) or when a
    /// reload of `config.toml` turns it back on after a goodbye; `None` for
    /// no helper.
    pub helper: Option<Arc<dyn HelperLauncher>>,
    /// The keeper (ADR-0037): every terminal started is registered with it, and closed in it whenever it ends.
    /// [`NoKeeper`] for none.
    pub keeper: Arc<dyn TerminalKeeper>,
    /// Why crash protection is off as the server starts, which the Overview then says and the first window is told
    /// (#442). `None` with a keeper, and for a server that runs without one on purpose (a test, a `--foreground`
    /// run): it says nothing.
    pub crash_protection_off: Option<CrashProtectionOffView>,
    /// Log the latency split trace's server half: for each key, the update that answered it, at `info` on
    /// target `witty_latency` (`WITTY_LATENCY_TRACE=1`; see `crate::latency`). Off, nothing is recorded.
    pub latency_trace: bool,
    /// Settings that change while the server runs. The router applies the newest pending value;
    /// `crossbeam_channel::never()` for none.
    pub live: Receiver<LiveSettings>,
    /// Copies of the locks the composition root holds for the server's run, which an upgrade hands to the newer
    /// build's server (ADR-0037). `None`: this server cannot hand itself over, and refuses an upgrade.
    pub locks: Option<ServerLocks>,
    /// The layouts as bytes in the stored format, which an upgrade sends to the newer build's server (ADR-0037).
    /// `None`: this server cannot hand itself over, and refuses an upgrade.
    pub layout_codec: Option<Arc<dyn LayoutCodec>>,
    /// Refuse the next attempt to start the outgoing takeover thread, after the pause.
    #[cfg(feature = "testing")]
    pub fail_takeover_spawn: bool,
    /// Called on the takeover thread when this server hands itself over, after the new server's `Hello` and before
    /// the state part (or `Refused`): a test seam that holds the handoff there (`witty-server-app`'s
    /// `takeover-faults`). It returns within a bound of its own. `None` in a shipped server: nothing is held.
    pub takeover_hold: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Copies of the descriptors of the locks a server holds for its run: an upgrade sends them to the newer build's
/// server, and a passed descriptor keeps its `flock`, since the lock belongs to the open file every copy shares. The
/// locks themselves stay with the composition root, which lets go of them when the server returns, as without an
/// upgrade.
#[derive(Debug)]
pub struct ServerLocks {
    /// `server.lock` in the runtime folder.
    pub server: OwnedFd,
    /// `state.lock` in the state folder.
    pub state: OwnedFd,
}

/// Scrollback lines kept per terminal when nothing sets it: `config.toml`'s default `scrollback_lines`.
const DEFAULT_SCROLLBACK: usize = 10_000;

impl ServerConfig {
    /// A server that keeps Recently closed in `store`, starts terminals with
    /// `spawner` and applies `settings` at start. Every other field has its
    /// production default; the composition root, a tool or a test sets the
    /// fields it needs: no saved layouts or messages, no shell integration scripts, no
    /// host name, no context, no program providers, no agents, no tray helper, no keeper (and nothing said of it), no
    /// reloads, no locks or layout codec to hand over, and no takeover hold.
    #[must_use]
    pub fn new(
        store: Box<dyn SessionStore>,
        spawner: Arc<dyn TerminalSpawner>,
        settings: LiveSettings,
    ) -> Self {
        Self {
            settings,
            store,
            layouts: Box::new(NoLayouts),
            mailbox: Box::new(NoMailbox),
            spawner,
            queue_budget: QueueBudget::default(),
            integration_dir: None,
            host_name: None,
            intervals: Intervals::default(),
            exit_waits: ExitWaits::default(),
            selection_limit: MAX_SELECTION_BYTES,
            context: Box::new(NoContext),
            programs: Vec::new(),
            git: None,
            hosting_providers: Vec::new(),
            hosting_prefs: None,
            discovery: None,
            agents: Arc::new(NoAgents),
            inbox: RouterInbox::new(),
            hook_socket: None,
            control_socket: None,
            helper: None,
            keeper: Arc::new(NoKeeper),
            crash_protection_off: None,
            latency_trace: false,
            live: crossbeam_channel::never(),
            locks: None,
            layout_codec: None,
            #[cfg(feature = "testing")]
            fail_takeover_spawn: false,
            takeover_hold: None,
        }
    }
}

/// Whether a program in the focused terminal may write the clipboard (OSC 52).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipboardWrites {
    /// Without asking.
    #[default]
    Allow,
    /// The window asks before each write.
    Ask,
    /// Never.
    Deny,
}

/// The settings of `config.toml` the server applies: given at start
/// ([`ServerConfig::settings`]) and on each reload ([`ServerConfig::live`]),
/// by the same code.
///
/// `status` and `clipboard_writes` reach every terminal at once; the rest applies to terminals started after the change.
#[derive(Clone, Debug)]
pub struct LiveSettings {
    /// Program and arguments started in new terminals (see [`crate::shell_choice`]).
    pub shell: Vec<String>,
    /// Tried in order when `shell` cannot be started; the first that starts
    /// replaces `shell` until the next reload of the settings, and every window is
    /// told (a `Notice` naming the `shell` setting), or the first to attach when none
    /// is open.
    pub fallback_shells: Vec<Vec<String>>,
    /// The emulator settings of new terminals: scrollback lines and the kitty
    /// keyboard protocol (`[keyboard] kitty_protocol`).
    pub emulator: EmulatorSettings,
    /// Whether new shells get integration when a launch does not say: an
    /// `Attach` without a launch, a plain new tab or split, the scratch
    /// terminal, a reopened session.
    pub shell_integration: bool,
    /// The time limits of every terminal's status (`[status]`).
    pub status: StatusThresholds,
    /// `[notifications] enabled || [tray] enabled`.
    pub helper_wanted: bool,
    /// Opt-in per-profile terminal palettes in light, dark order.
    pub schemes: std::collections::HashMap<String, [witty_term::TerminalColors; 2]>,
    /// `[clipboard] program_writes`. A question already asked keeps its answer.
    pub clipboard_writes: ClipboardWrites,
    /// Messages a pair of agents exchanges before the user is asked whether they may continue.
    pub pause_after: u8,
}

impl LiveSettings {
    /// `shell` in every new terminal, with no fallback shells, no tray helper
    /// wanted, and `config.toml`'s defaults for the rest.
    #[must_use]
    pub fn new(shell: Vec<String>) -> Self {
        Self {
            shell,
            fallback_shells: Vec::new(),
            emulator: EmulatorSettings {
                colors: None,
                scrollback: DEFAULT_SCROLLBACK,
                kitty_keyboard: true,
                grapheme_clustering: false,
            },
            shell_integration: true,
            status: StatusThresholds::default(),
            helper_wanted: false,
            schemes: std::collections::HashMap::new(),
            clipboard_writes: ClipboardWrites::default(),
            pause_after: DEFAULT_PAUSE_AFTER,
        }
    }
}

/// How long the exit path waits for what the server does not control.
/// [`ExitWaits::default`] in production.
#[derive(Clone, Copy, Debug)]
pub struct ExitWaits {
    /// The store's last save of Recently closed ([`STORE_WAIT`]). Then the
    /// server returns anyway and logs at `error` that Recently closed may be
    /// stale.
    pub store: Duration,
    /// How long a server that no client has reached waits for one
    /// (`NO_CLIENT_EXIT`). Then, holding no terminals, it exits as when
    /// its last client and terminal are gone.
    pub no_client: Duration,
    /// How long a connection has for its whole handshake
    /// ([`HANDSHAKE_TIMEOUT`]). After the exit decision, the server waits
    /// at most this long for windows welcomed before it, to close them.
    pub handshake: Duration,
}

/// How long a server that no client has reached (a window, the tray helper,
/// an empty window, or a refused attach) waits for one before it exits: its
/// launch gave up or died.
const NO_CLIENT_EXIT: Duration = Duration::from_secs(30);

impl Default for ExitWaits {
    fn default() -> Self {
        Self {
            store: STORE_WAIT,
            no_client: NO_CLIENT_EXIT,
            handshake: HANDSHAKE_TIMEOUT,
        }
    }
}

/// A [`LayoutStore`] that keeps nothing: no layouts are saved or restored. For tests and tools that do not need
/// them.
pub struct NoLayouts;

impl LayoutStore for NoLayouts {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        Ok(SavedLayout::default())
    }

    fn save(&self, _layout: &SavedLayout) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A [`MailboxStore`] that keeps nothing: no messages are saved or restored. For tests and tools that do not need
/// them.
pub struct NoMailbox;

impl MailboxStore for NoMailbox {
    fn load(&self) -> Result<SavedMailbox, StoreError> {
        Ok(SavedMailbox::default())
    }

    fn save(&self, _mailbox: &SavedMailbox) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A [`ContextSpawner`] whose service resolves nothing: terminals never get
/// a context. For tests and tools that do not need one.
pub struct NoContext;

impl ContextSpawner for NoContext {
    fn start(self: Box<Self>, _sink: Arc<dyn ContextSink>) -> Box<dyn ContextService> {
        Box::new(NoContextService)
    }
}

/// The service [`NoContext`] starts: every request is ignored.
struct NoContextService;

impl ContextService for NoContextService {
    fn locate(&self, _key: ContextKey, _folder: ContextFolder) {}

    fn refresh(&self, _terminal: TerminalId) {}

    fn forget(&self, _terminal: TerminalId) {}
}

#[test]
fn no_mailbox_meets_the_store_contract() {
    use witty_core::conformance::{Retention, mailbox_store_conformance};
    mailbox_store_conformance(|| NoMailbox, Retention::Discards);
}

#[test]
fn no_context_meets_the_silent_context_service_contract() {
    witty_core::conformance::silent_context_service_conformance(NoContext);
}
