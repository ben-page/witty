//! The agent host: one thread (`witty-agents`) that detects agents, runs their monitors, does
//! every file read and watch they ask for, takes hook events, asks for and performs the
//! consented settings write, and has agents told that messages wait for them.
//!
//! The server talks to it through [`AgentService`] and hears back through an [`AgentSink`];
//! nothing here runs on the router, a PTY reader or the render loop.

mod background;
mod budget;
mod command;
mod consent;
mod foreground;
mod messaging_answers;
mod messaging_consent;
mod messaging_gate;
mod messaging_jobs;
mod messaging_kinds;
mod messaging_sessions;
mod messaging_setup;
mod messaging_stored;
mod talk;
mod terminal;
#[cfg(test)]
mod tests;
mod wake;

use std::collections::{HashMap, VecDeque};
use std::io;
use std::os::fd::OwnedFd;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, never, select, tick, unbounded};
use witty_core::TerminalId;
use witty_core::messaging::AgentProcess;
use witty_core::{
    AdapterId, AgentAdapter, AgentInput, AgentSessionId, CallerId, ConsentChoiceCore,
    DetectContext, Detection, LaunchPlan, LaunchRequest, MonitorContext,
};
use witty_core::{AgentEvent, AgentSink, ConsentState, ConsentStore, ProcessLookup};
use witty_platform::{FileStamp, Listener, PlatformError};

use self::budget::Budget;
pub use self::command::{CommandRunner, SystemRunner};
use self::consent::Consent;
use self::foreground::Groups;
use self::messaging_answers::SAVE_RETRY;
use self::messaging_consent::Messages;
use self::messaging_gate::Gate;
use self::messaging_jobs::SetupDone;
pub use self::talk::{Heard, Talk};
use self::terminal::{Agent, Driven, HookSource, Pace, Terminal, drive, resume, start};
pub use self::wake::HostMessaging;
use self::wake::{Done, WAKE_LIMIT, Wakes};
use crate::control::{Ancestors, ControlListener, ControlSink};
use crate::files::{Watch, confine};
use crate::guard::guarded;
use crate::hook_listener::HOOK_LINE_TIMEOUT;
use crate::hook_listener::HookListener;
use crate::paths::lexical;
use crate::service::{AgentCmd, AgentService, LastSave};
use crate::{TICK_INTERVAL, settings_write};

/// How often watched files are checked. Also a drive's default slice: one terminal's monitor holds the
/// host thread about that long before its remaining inputs wait behind the other terminals' work.
pub(crate) const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// A monitor step longer than this is reported at `warn` (#282). A reporting threshold, not a
/// limit: the step has already run, and its monitor runs on. It is 20 times the slowest valid step
/// measured, rounded up to the ms: `replay/long_line_step`'s median, 49.03 ms in a release build,
/// the step that completes a transcript line just under the parser's 16 MiB cap (a base64 image)
/// and parses the rest of an 8 MiB watch chunk of short lines.
const SLOW_STEP: Duration = Duration::from_millis(981);
/// The shortest interval the host runs at: a zero one would make its timers fire without pause.
const MIN_INTERVAL: Duration = Duration::from_millis(1);
/// How long dropping the host waits for its thread.
const STOP_WAIT: Duration = Duration::from_secs(1);
/// The host thread's name.
const THREAD_NAME: &str = "witty-agents";

/// The agent host's intervals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct AgentHostConfig {
    /// How often watched files are checked.
    pub poll_interval: Duration,
    /// How long one terminal's monitor may run in a row: past it, that terminal's remaining inputs
    /// wait behind the other terminals' work.
    pub slice: Duration,
    /// How often the host sends `AgentInput::Tick`.
    pub tick_interval: Duration,
    /// How long a hook peer has to send its whole line.
    pub hook_line_timeout: Duration,
    /// How long a command that wakes an agent may take, before it is killed.
    pub wake_limit: Duration,
    /// How long after a failed save of the answers about messages they are saved again. Each further pause is longer.
    pub save_retry: Duration,
}

impl AgentHostConfig {
    /// A configuration polling every `poll_interval`, ticking every `tick_interval`, and giving a
    /// hook peer `hook_line_timeout` for its line. A command that wakes an agent has 10 s, and
    /// answers that could not be saved are saved again after 5 s. One terminal's monitor may run for
    /// `poll_interval` in a row.
    #[must_use]
    pub const fn new(
        poll_interval: Duration,
        tick_interval: Duration,
        hook_line_timeout: Duration,
    ) -> Self {
        Self {
            poll_interval,
            slice: poll_interval,
            tick_interval,
            hook_line_timeout,
            wake_limit: WAKE_LIMIT,
            save_retry: SAVE_RETRY,
        }
    }
}

impl Default for AgentHostConfig {
    /// Polls every 250 ms, ticks every 2 s, and gives a hook peer 2 s for its line and a wake command 10 s.
    fn default() -> Self {
        Self::new(POLL_INTERVAL, TICK_INTERVAL, HOOK_LINE_TIMEOUT)
    }
}

/// Why the agent host could not start.
#[derive(Debug, thiserror::Error)]
pub enum AgentHostError {
    /// The hook socket could not be bound.
    #[error("cannot listen for hooks at {path}: {source}")]
    Listen {
        /// The socket path.
        path: PathBuf,
        /// The cause.
        source: PlatformError,
    },
    /// A thread could not be started.
    #[error("cannot start thread {name}: {source}")]
    Thread {
        /// The thread's name.
        name: String,
        /// The cause.
        source: io::Error,
    },
}

/// An adapter with the id, name, icon and file roots read once at start, so no later lookup can reach
/// a panicking adapter.
#[derive(Clone)]
pub(crate) struct Registered {
    pub(crate) adapter: Arc<dyn AgentAdapter>,
    pub(crate) id: AdapterId,
    pub(crate) name: String,
    icon: Option<witty_core::AgentIcon>,
    /// The folders its monitors may read and watch (ADR-0019), normalised and absolute; a root that is relative, holds
    /// a NUL or climbs above `/` is dropped. None if reading them panicked.
    pub(crate) roots: Arc<[PathBuf]>,
    open_dirs: Vec<String>,
    /// How its agents exchange messages: how a caller is identified, and whether they wait for notices themselves.
    /// `None` if they cannot.
    messaging: Option<(CallerId, bool)>,
    /// Its hooks may run outside the terminal they name.
    shared_hooks: bool,
}

/// `roots` normalised ([`lexical`]) once, so a read or watch compares against them as they are.
/// A root that is relative, holds a NUL or climbs above `/` is dropped, with a warning.
fn normalise_roots(id: &AdapterId, roots: Vec<String>) -> Arc<[PathBuf]> {
    roots
        .into_iter()
        .filter_map(|root| {
            let norm = lexical(&root);
            if norm.is_none() {
                tracing::warn!(
                    adapter = %id,
                    root = %root.escape_debug(),
                    "file root is not a usable absolute folder; ignored"
                );
            }
            norm
        })
        .collect()
}

impl Registered {
    /// Reads `adapter`'s id, name and file roots; `None` (logged) if it panics reading the id or
    /// the name. A panic reading the roots leaves it with none.
    fn read(adapter: Arc<dyn AgentAdapter>) -> Option<Self> {
        let (id, name) = guarded("adapter identity", || {
            (adapter.id(), adapter.display_name())
        })?;
        let icon = guarded("adapter icon", || adapter.icon()).flatten();
        let roots = guarded("file roots", || adapter.file_roots()).unwrap_or_default();
        let roots = normalise_roots(&id, roots);
        let open_dirs = guarded("open_file_dirs", || adapter.open_file_dirs())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|dir| confine(&roots, &dir)?.into_os_string().into_string().ok())
            .collect();
        let messaging = guarded("messaging", || {
            adapter.messaging().map(|m| (m.caller(), m.waits()))
        })
        .flatten();
        let shared_hooks = guarded("shared hooks", || adapter.hooks_are_shared());
        Some(Self {
            adapter,
            id,
            name,
            icon,
            roots,
            open_dirs,
            messaging,
            // A panic is no word that they stay in their terminal.
            shared_hooks: shared_hooks.unwrap_or(true),
        })
    }

    /// Writes the adapter's global integration into its settings file: the path written, or
    /// why not; `None` if the adapter offers no integration now. A panic in the adapter is a
    /// failed write.
    fn write_integration(
        &self,
        offered: FileStamp,
    ) -> Option<Result<String, settings_write::WriteError>> {
        let panicked = || Some(Err(settings_write::WriteError::AdapterPanicked));
        let Some(integration) = guarded("integration", || self.adapter.integration()) else {
            return panicked();
        };
        let integration = integration?;
        let Some(global) = guarded("global integration", || integration.global_integration())
        else {
            return panicked();
        };
        let global = global?;
        Some(
            settings_write::apply(Path::new(&global.path), integration, offered)
                .map(|()| global.path),
        )
    }
}

/// What reaches the host thread.
pub(crate) enum HostMsg {
    Cmd(AgentCmd),
    /// A hook line for a terminal: the adapter it names, if any, the agent process that ran the hook, if its client
    /// could tell, and the event's JSON.
    Hook {
        terminal: TerminalId,
        adapter: Option<AdapterId>,
        process: Option<AgentProcess>,
        json: Vec<u8>,
    },
    /// The stored answers about messages are this server's, if they are such a last save.
    TakeAnswers {
        last: LastSave,
        taken: Sender<()>,
    },
    /// This server, `own`, saves them for the last time.
    LeaveAnswers {
        own: Option<AgentProcess>,
        saved: Sender<bool>,
    },
    /// An upgrade did not happen.
    GoOnWithSetups,
    Stop,
}

/// The running agent host. Dropping the last handle stops its thread, its hook socket and its control socket.
pub struct AgentHost {
    tx: Sender<HostMsg>,
    adapters: Vec<Registered>,
    /// How long a hook peer has to send its line, for a hook socket given later (`listen_hooks`).
    hook_line_timeout: Duration,
    /// `None` without a hook socket, and once an upgrade released it.
    hooks: Mutex<Option<HookListener>>,
    ancestors: Ancestors,
    /// `None` until `listen_control`, and again once an upgrade released it.
    control: Mutex<Option<ControlListener>>,
    /// Whether an agent's configuration may be changed.
    gate: Arc<Gate>,
    /// Closed once the host thread has ended.
    ended: Receiver<()>,
}

impl AgentHost {
    /// Starts the host thread, and the hook socket at `hook_socket` if given. Foreground
    /// processes come from `processes` (the composition root passes
    /// [`SystemProcesses`](crate::SystemProcesses); a test fakes it) and the intervals from `cfg`.
    /// An interval under 1 ms is raised to 1 ms. `messaging` is what messages between agents need.
    ///
    /// # Errors
    /// [`AgentHostError::Listen`] if the hook socket cannot be bound (another server holds it);
    /// [`AgentHostError::Thread`] if a thread cannot start.
    pub fn start(
        adapters: Vec<Arc<dyn AgentAdapter>>,
        consent: Box<dyn ConsentStore>,
        hook_socket: Option<PathBuf>,
        sink: Arc<dyn AgentSink>,
        processes: Box<dyn ProcessLookup>,
        cfg: AgentHostConfig,
        messaging: HostMessaging,
    ) -> Result<Arc<Self>, AgentHostError> {
        let (tx, rx) = unbounded();
        let hook_line_timeout = cfg.hook_line_timeout.max(MIN_INTERVAL);
        let hooks = hook_socket
            .map(|p| HookListener::start(&p, tx.clone(), hook_line_timeout))
            .transpose()?;
        let ancestors = Arc::clone(&messaging.ancestors);
        let adapters: Vec<Registered> = adapters.into_iter().filter_map(Registered::read).collect();
        let gate = Arc::new(Gate::default());
        let host = HostThread::new(
            adapters.clone(),
            consent,
            Arc::clone(&sink),
            processes,
            cfg,
            messaging,
            Arc::clone(&gate),
        );
        let (alive, ended) = bounded(0);
        thread::Builder::new()
            .name(THREAD_NAME.to_owned())
            .spawn(move || {
                run_guarded(host, &rx, &*sink);
                drop::<Sender<()>>(alive);
            })
            .map_err(|source| AgentHostError::Thread {
                name: THREAD_NAME.to_owned(),
                source,
            })?;
        Ok(Arc::new(Self {
            tx,
            adapters,
            hook_line_timeout,
            hooks: Mutex::new(hooks),
            ancestors,
            control: Mutex::new(None),
            gate,
            ended,
        }))
    }
}

/// Runs the host; if it ends by a panic anyway, logs it and tells the sink once that agent
/// features stopped. The thread is not restarted: its terminals' state is gone.
fn run_guarded(host: HostThread, rx: &Receiver<HostMsg>, sink: &dyn AgentSink) {
    if catch_unwind(AssertUnwindSafe(|| host.run(rx))).is_err() {
        tracing::error!("agent host thread panicked; agent features are off until a restart");
        // A sink that panics in turn loses the notice, not the process.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            sink.event(AgentEvent::Notice(
                "Agent features stopped because of an internal error and stay off until the server restarts."
                    .to_owned(),
            ));
        }));
    }
}

impl Drop for AgentHost {
    fn drop(&mut self) {
        let _ = self.tx.send(HostMsg::Stop);
        // The process may end after this, and an answer of the user's may not be saved yet.
        let _ = self.ended.recv_timeout(STOP_WAIT);
    }
}

impl AgentService for AgentHost {
    fn send(&self, cmd: AgentCmd) {
        let _ = self.tx.send(HostMsg::Cmd(cmd));
    }

    fn launch_prefix(&self, adapter: &AdapterId, argv: &[String]) -> &'static [&'static str] {
        self.adapters
            .iter()
            .find(|a| a.id == *adapter)
            .and_then(|a| guarded("launch prefix", || a.adapter.launch_prefix(argv)))
            .unwrap_or_default()
    }

    fn launch_plan(&self, adapter: &AdapterId, req: &LaunchRequest) -> Option<LaunchPlan> {
        let a = self.adapters.iter().find(|a| a.id == *adapter)?;
        guarded("launch plan", || a.adapter.launch_plan(req)).flatten()
    }

    fn resume_command(&self, adapter: &AdapterId, session: &AgentSessionId) -> Option<Vec<String>> {
        let a = self.adapters.iter().find(|a| a.id == *adapter)?;
        guarded("resume command", || a.adapter.resume_command(session)).flatten()
    }

    fn restart_command(
        &self,
        adapter: &AdapterId,
        session: Option<&AgentSessionId>,
    ) -> Option<Vec<String>> {
        let a = self.adapters.iter().find(|a| a.id == *adapter)?;
        guarded("restart command", || {
            Some(a.adapter.messaging()?.restart(session))
        })
        .flatten()
    }

    fn copy_hook_listener(&self) -> Option<OwnedFd> {
        let hooks = self.hooks.lock().unwrap_or_else(PoisonError::into_inner);
        match hooks.as_ref()?.copy_fd() {
            Ok(fd) => Some(fd),
            Err(e) => {
                tracing::warn!(error = %e, "could not copy the hook socket");
                None
            }
        }
    }

    fn release_hooks(&self) -> Option<OwnedFd> {
        let hooks = self
            .hooks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        hooks?.release()
    }

    fn listen_hooks(&self, listener: Listener) -> bool {
        let mut hooks = self.hooks.lock().unwrap_or_else(PoisonError::into_inner);
        if hooks.is_some() {
            tracing::warn!("a second hook socket was given; dropped");
            return false;
        }
        match HookListener::on(listener, self.tx.clone(), self.hook_line_timeout) {
            Ok(l) => {
                *hooks = Some(l);
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "no hook socket: agents' hooks stay silent");
                false
            }
        }
    }

    fn listen_control(&self, path: &Path, sink: Arc<dyn ControlSink>) -> bool {
        let mut control = self.control.lock().unwrap_or_else(PoisonError::into_inner);
        if control.is_some() {
            tracing::warn!("a second control socket was asked for; the first one stays");
            return false;
        }
        match ControlListener::start(path, Arc::clone(&self.ancestors), sink) {
            Ok(l) => {
                *control = Some(l);
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "no control socket: agents cannot message each other");
                false
            }
        }
    }

    fn release_control(&self) {
        // Taken first, so that the lock is not held while this waits.
        let control = self
            .control
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(control) = control {
            control.release();
        }
    }

    fn hold_setups(&self) -> bool {
        self.gate.hold()
    }

    fn go_on_with_setups(&self) {
        // Here and not on the thread: the next upgrade may hold them again before that gets to it.
        if self.gate.release() {
            let _ = self.tx.send(HostMsg::GoOnWithSetups);
        }
    }

    fn leave_answers(&self, own: Option<AgentProcess>) -> Option<Receiver<bool>> {
        let (saved, whether) = bounded(1);
        let _ = self.tx.send(HostMsg::LeaveAnswers { own, saved });
        Some(whether)
    }

    fn take_answers(&self, last: LastSave, wait: Duration) {
        let (taken, done) = bounded(1);
        let _ = self.tx.send(HostMsg::TakeAnswers { last, taken });
        if done.recv_timeout(wait).is_err() {
            tracing::warn!(
                ?wait,
                "the answers about agent messages are not read in time"
            );
        }
    }
}

/// The host thread's clock: read before and after each monitor step.
type Clock = Box<dyn Fn() -> Instant + Send>;

/// The state the host thread owns.
struct HostThread {
    /// Registration order breaks ties between equally strong detections.
    adapters: Vec<Registered>,
    /// Folders to sample across all adapters, each confined to the requesting adapter's roots.
    open_file_dirs: Vec<String>,
    sink: Arc<dyn AgentSink>,
    processes: Box<dyn ProcessLookup>,
    consent: Consent,
    terminals: HashMap<TerminalId, Terminal>,
    /// The terminals with inputs waiting ([`Terminal::deferred`]), each once, in the order they
    /// run next.
    deferred: VecDeque<TerminalId>,
    cfg: AgentHostConfig,
    budget: Budget,
    clock: Clock,
    /// The user's answers about messages, and what follows from them.
    messages: Messages,
    /// Another server uses the stored ones still.
    answers_later: bool,
    wakes: Wakes,
}

/// Puts `terminal` at the back of `waiting` if a drive left it work; a terminal already there
/// keeps its place.
fn wait_behind(waiting: &mut VecDeque<TerminalId>, terminal: TerminalId, driven: Driven) {
    if driven == Driven::Deferred && !waiting.contains(&terminal) {
        waiting.push_back(terminal);
    }
}

/// What woke the host loop.
enum Wake {
    Msg(Result<HostMsg, crossbeam_channel::RecvError>),
    /// A command that wakes an agent ended.
    Woken(Done),
    /// An agent's configuration was changed for messages, or was not.
    SetUp(SetupDone),
    /// Answers about messages are to be saved again.
    Save,
    Poll,
    Tick,
    /// Nothing: a terminal has inputs waiting.
    Deferred,
}

impl HostThread {
    fn new(
        adapters: Vec<Registered>,
        consent: Box<dyn ConsentStore>,
        sink: Arc<dyn AgentSink>,
        processes: Box<dyn ProcessLookup>,
        cfg: AgentHostConfig,
        messaging: HostMessaging,
        gate: Arc<Gate>,
    ) -> Self {
        let open_file_dirs = adapters
            .iter()
            .flat_map(|a| a.open_dirs.iter().cloned())
            .collect();
        Self {
            adapters,
            open_file_dirs,
            sink,
            processes,
            consent: Consent::new(consent),
            terminals: HashMap::new(),
            deferred: VecDeque::new(),
            cfg,
            budget: Budget {
                slice: cfg.slice.max(MIN_INTERVAL),
                slow_step: SLOW_STEP,
            },
            clock: Box::new(Instant::now),
            messages: Messages::new(messaging.consent, cfg.save_retry.max(MIN_INTERVAL), gate),
            answers_later: messaging.consent_later,
            wakes: Wakes::new(messaging.runner, messaging.env, cfg.wake_limit),
        }
    }

    /// Runs one slice of the first waiting terminal's inputs; it goes to the back if some are
    /// still left.
    fn resume_next(&mut self) {
        let Some(terminal) = self.deferred.pop_front() else {
            return;
        };
        let pace = Pace {
            budget: self.budget,
            clock: &*self.clock,
        };
        if let Some(t) = self.terminals.get_mut(&terminal) {
            let driven = resume(&*self.sink, terminal, t, pace);
            wait_behind(&mut self.deferred, terminal, driven);
        }
    }

    fn run(mut self, rx: &Receiver<HostMsg>) {
        let (poll, wake, idle) = (
            tick(self.cfg.poll_interval.max(MIN_INTERVAL)),
            tick(self.cfg.tick_interval.max(MIN_INTERVAL)),
            never(),
        );
        let (woken, set_up) = (self.wakes.done(), self.messages.done());
        if !self.answers_later {
            self.take_answers(LastSave::Any);
        }
        loop {
            // Polls run for monitors and for programs in their recheck window; ticks for monitors,
            // for unrecognised programs (looking for an `exec`), for shells in front (looking
            // for an agent behind them) and for agents not in front (looking whether they still
            // run). With none of them the thread sleeps until a command.
            let monitors = self.terminals.values().any(|t| t.agent.is_some());
            let rechecking = self
                .terminals
                .values()
                .any(|t| t.unrecognised_program() && t.recheck_poll.is_some());
            let watching = self.terminals.values().any(|t| {
                t.unrecognised_program() || t.shell_in_front().is_some() || t.agent_aside()
            });
            let poll = if monitors || rechecking { &poll } else { &idle };
            let wake = if monitors || watching { &wake } else { &idle };
            let save = self.messages.save_due();
            // With inputs waiting the loop does not sleep: it takes one event if any is ready,
            // then every message already there (`take_arrived`), then runs one waiting
            // terminal's next slice.
            let event = if self.deferred.is_empty() {
                select! {
                    recv(rx) -> msg => Wake::Msg(msg),
                    recv(woken) -> done => done.map_or(Wake::Deferred, Wake::Woken),
                    recv(set_up) -> done => done.map_or(Wake::Deferred, Wake::SetUp),
                    recv(save) -> _ => Wake::Save,
                    recv(poll) -> _ => Wake::Poll,
                    recv(wake) -> _ => Wake::Tick,
                }
            } else {
                select! {
                    recv(rx) -> msg => Wake::Msg(msg),
                    recv(woken) -> done => done.map_or(Wake::Deferred, Wake::Woken),
                    recv(set_up) -> done => done.map_or(Wake::Deferred, Wake::SetUp),
                    recv(save) -> _ => Wake::Save,
                    recv(poll) -> _ => Wake::Poll,
                    recv(wake) -> _ => Wake::Tick,
                    default => Wake::Deferred,
                }
            };
            let go_on = match event {
                Wake::Msg(Ok(msg)) => self.on_msg(msg),
                Wake::Msg(Err(_)) => false,
                Wake::Woken(done) => {
                    self.on_woken(done);
                    true
                }
                Wake::SetUp(done) => {
                    self.on_setup_done(done);
                    true
                }
                Wake::Save => {
                    self.messages.save_again();
                    true
                }
                Wake::Poll => {
                    self.recheck_foregrounds();
                    self.poll_watches();
                    true
                }
                Wake::Tick => {
                    self.tick();
                    true
                }
                Wake::Deferred => true,
            };
            if !go_on || !self.take_arrived(rx) {
                break;
            }
            self.resume_next();
            self.settle_sessions();
        }
        self.messages.stop();
    }

    /// Handles a command or a hook line; false for `Stop`.
    fn on_msg(&mut self, msg: HostMsg) -> bool {
        match msg {
            HostMsg::Cmd(cmd) => self.on_cmd(cmd),
            HostMsg::Hook {
                terminal,
                adapter,
                process,
                json,
            } => self.on_hook(terminal, adapter.as_ref(), process, json),
            HostMsg::TakeAnswers { last, taken } => {
                self.take_answers(last);
                let _ = taken.send(());
            }
            HostMsg::LeaveAnswers { own, saved } => {
                let _ = saved.send(self.leave_answers(own));
            }
            HostMsg::GoOnWithSetups => self.go_on_with_setups(),
            HostMsg::Stop => return false,
        }
        true
    }

    /// With a terminal's inputs waiting, handles the messages that have already arrived, so the
    /// waiting inputs run behind the other terminals' work and not one message per slice. Only
    /// those there now: messages arriving meanwhile wait for the next turn, so a flood cannot
    /// keep the waiting terminal from its slice. False if one was `Stop` or the channel closed.
    fn take_arrived(&mut self, rx: &Receiver<HostMsg>) -> bool {
        if self.deferred.is_empty() {
            return true;
        }
        for _ in 0..rx.len() {
            match rx.try_recv() {
                Ok(msg) => {
                    if !self.on_msg(msg) {
                        return false;
                    }
                }
                Err(crossbeam_channel::TryRecvError::Empty) => return true,
                Err(crossbeam_channel::TryRecvError::Disconnected) => return false,
            }
        }
        true
    }

    fn on_cmd(&mut self, cmd: AgentCmd) {
        match cmd {
            AgentCmd::TerminalStarted {
                terminal,
                cwd,
                profile_adapter,
            } => {
                self.terminals.insert(
                    terminal,
                    Terminal {
                        cwd,
                        profile_adapter,
                        ..Terminal::default()
                    },
                );
                self.detect(terminal, false);
            }
            AgentCmd::Foreground {
                terminal,
                pid,
                shell,
            } => {
                let Some(t) = self.terminals.get_mut(&terminal) else {
                    return;
                };
                let first = !std::mem::replace(&mut t.foreground_told, true);
                t.foreground_pid = pid;
                t.foreground_shell = shell;
                t.recheck_poll = Some(0);
                if shell {
                    // The agent the hooks came from has left.
                    t.hook = HookSource::None;
                }
                self.resolve_foreground(terminal);
                self.detect(terminal, true);
                if shell {
                    self.look_behind_shell(terminal, &Groups::new());
                } else {
                    self.clear_background(terminal);
                }
                if first {
                    self.agent_process_known(terminal);
                }
            }
            AgentCmd::StatusApp { terminal, app } => {
                if let Some(t) = self.terminals.get_mut(&terminal) {
                    t.status_app = (!app.is_empty()).then_some(app);
                    self.detect(terminal, false);
                }
            }
            AgentCmd::TerminalTitle { terminal, title } => {
                self.feed(terminal, AgentInput::TerminalTitle(title));
            }
            AgentCmd::TerminalEnded { terminal } => {
                self.terminals.remove(&terminal);
            }
            AgentCmd::Consent { adapter, choice } => {
                self.on_consent(&adapter, choice);
                self.offer_messages(None);
            }
            AgentCmd::ConsentDropped { adapter } => self.consent.dropped(&adapter),
            AgentCmd::AskMessages { adapter, window } => self.ask_messages(&adapter, window),
            AgentCmd::MessagesConsent {
                adapter,
                question,
                choice,
            } => self.on_messages_consent(&adapter, question, choice),
            AgentCmd::MessagesConsentDropped { adapter, question } => {
                self.messages_consent_dropped(&adapter, question);
            }
            AgentCmd::OfferMessages { shown } => self.offer_messages_in(&shown),
            AgentCmd::TurnMessagesOff { adapter } => self.turn_messages_off(&adapter),
            AgentCmd::Wake {
                terminal,
                session,
                wake,
            } => self.wake(terminal, session, wake),
        }
    }

    /// Re-runs detection for `terminal`: starts, replaces or ends its monitor, or tells the
    /// running one about a new foreground process.
    fn detect(&mut self, terminal: TerminalId, foreground_changed: bool) {
        let Some(t) = self.terminals.get(&terminal) else {
            return;
        };
        let mut cx = DetectContext {
            profile_adapter: t.profile_adapter.clone(),
            foreground: t.foreground.clone(),
            status_app: t.status_app.clone(),
            identity_files: t.identity_files.clone(),
            hook_seen: false,
        };
        let found = self
            .adapters
            .iter()
            .enumerate()
            .filter_map(|(i, a)| {
                cx.hook_seen = match &t.hook {
                    HookSource::None => false,
                    HookSource::Legacy => true,
                    HookSource::Named(id) => id == &a.id,
                };
                let d = guarded("detect", || a.adapter.detect(&cx)).unwrap_or(Detection::No);
                (d != Detection::No).then_some((i, d))
            })
            .min_by_key(|(_, d)| match d {
                Detection::ByProfile => 0,
                Detection::ByProcess => 1,
                Detection::ByHook => 2,
                Detection::ByStatusApp => 3,
                Detection::No => 4,
            });
        let current = t.agent.as_ref().map(|a| (a.adapter, a.detection, a.latest));
        match (current, found) {
            // The same adapter, and the change gains no read rights (a monitor's rights are those
            // of the detection it started with): the monitor and its activity stay, as when a
            // hook's agent is found by process or a process exits to a shell.
            (Some((cur, started, latest)), Some((adapter, new)))
                if cur == adapter && (started.is_local() || !new.is_local()) =>
            {
                // A profile can have no launch hook option. Still require an actual
                // process match before offering a global edit.
                if foreground_changed
                    && new == Detection::ByProfile
                    && t.matched
                    && let Some(process) = cx.foreground.as_ref()
                {
                    let a = &self.adapters[adapter].adapter;
                    cx.profile_adapter = None;
                    if guarded("detect", || a.detect(&cx)) == Some(Detection::ByProcess)
                        && guarded("launch plan", || {
                            a.launch_plan(&LaunchRequest {
                                terminal,
                                argv: process.argv.clone(),
                            })
                        }) == Some(None)
                    {
                        self.offer_consent(terminal, adapter);
                    }
                }
                if foreground_changed {
                    // Before the monitor names the session it runs.
                    self.report_process(terminal, false);
                    self.feed(terminal, AgentInput::Foreground(cx.foreground));
                }
                if new == Detection::ByProcess && latest != Detection::ByProcess {
                    self.offer_consent(terminal, adapter);
                }
                if let Some(a) = self
                    .terminals
                    .get_mut(&terminal)
                    .and_then(|t| t.agent.as_mut())
                {
                    a.latest = new;
                }
            }
            (_, Some((adapter, detection))) => {
                self.start_monitor(terminal, adapter, detection);
            }
            (Some(_), None) => {
                if let Some(t) = self.terminals.get_mut(&terminal) {
                    t.end_monitor();
                }
                self.report_process(terminal, false);
                self.sink.event(AgentEvent::Ended { terminal });
            }
            (None, None) => {}
        }
    }

    fn start_monitor(&mut self, terminal: TerminalId, adapter: usize, detection: Detection) {
        let Some(t) = self.terminals.get_mut(&terminal) else {
            return;
        };
        let a = self.adapters[adapter].clone();
        t.end_monitor();
        let cx = MonitorContext {
            terminal,
            cwd: t.cwd.clone(),
            detection,
            foreground: t.foreground.clone(),
        };
        let Some((monitor, first)) = guarded("monitor", || a.adapter.monitor(cx)) else {
            return;
        };
        if t.had_monitor {
            // The new monitor reads its sources again from the start.
            self.sink.event(AgentEvent::ActivityReset { terminal });
        }
        t.had_monitor = true;
        t.agent = Some(Agent {
            adapter,
            detection,
            latest: detection,
            monitor,
            roots: Arc::clone(&a.roots),
            watches: Vec::new(),
            session: None,
            named_now: false,
        });
        self.sink.event(AgentEvent::Detected {
            terminal,
            adapter: a.id.clone(),
            name: a.name.clone(),
            icon: a.icon,
        });
        self.report_process(terminal, true);
        let Some(t) = self.terminals.get_mut(&terminal) else {
            return;
        };
        let pace = Pace {
            budget: self.budget,
            clock: &*self.clock,
        };
        let driven = start(&*self.sink, terminal, t, pace, first);
        wait_behind(&mut self.deferred, terminal, driven);
        if detection == Detection::ByProcess {
            self.offer_consent(terminal, adapter);
        }
        self.finish_change_with(&a.id);
        self.offer_messages(Some(terminal));
    }

    /// Asks the consent question about `adapter`'s global integration for its agent found by
    /// process in `terminal`, if [`Consent::offer`] says to.
    fn offer_consent(&mut self, terminal: TerminalId, adapter: usize) {
        // One question for a kind at a time.
        if self.messages.is_asking(&self.adapters[adapter].id) {
            return;
        }
        if let Some(ask) = self.consent.offer(terminal, &self.adapters[adapter]) {
            self.sink.event(ask);
        }
    }

    /// The user's answer to the consent question about `id`. `Add` is honoured only as the
    /// answer to a question asked in this run and not yet answered; "Not now" and "Never" only
    /// ever ask less, so they count either way. A "Never" the store cannot save holds for this
    /// run only, and a Notice says so.
    fn on_consent(&mut self, id: &AdapterId, choice: ConsentChoiceCore) {
        let offered = self.consent.answer(id);
        match choice {
            ConsentChoiceCore::NotNow => self.consent.not_now(id),
            ConsentChoiceCore::Never => {
                if let Err(e) = self.consent.remember(id, ConsentState::Never) {
                    let name = self
                        .adapters
                        .iter()
                        .find(|a| a.id == *id)
                        .map_or_else(|| id.to_string(), |a| a.name.clone());
                    self.sink.event(AgentEvent::Notice(format!(
                        "Could not save your answer for {name}; Witty may ask again after the \
                         server restarts: {e}"
                    )));
                }
            }
            ConsentChoiceCore::Add => {
                let Some(offered) = offered else {
                    tracing::warn!(adapter = %id, "Add with no consent question pending ignored");
                    return;
                };
                let Some(adapter) = self.adapters.iter().find(|a| a.id == *id).cloned() else {
                    tracing::warn!(adapter = %id, "consent for an unknown adapter ignored");
                    return;
                };
                let Some(result) = adapter.write_integration(offered) else {
                    tracing::warn!(adapter = %id, "consent for an adapter with no integration");
                    return;
                };
                match result {
                    Ok(path) => {
                        tracing::info!(adapter = %id, %path, "agent integration added");
                        self.consent.added(id);
                    }
                    Err(e) => {
                        tracing::warn!(adapter = %id, error = %e, "agent integration not added");
                        self.consent.add_failed(id);
                        self.sink.event(AgentEvent::Notice(format!(
                            "Could not add the {} integration: {e}",
                            adapter.name
                        )));
                    }
                }
            }
        }
    }

    /// A hook event for `terminal`. The first since its shell had the foreground lets the
    /// adapters look again: the foreground is sampled again unless an agent process is already
    /// recognised (the agent may be recognisable by now), and failing that an adapter may claim
    /// the terminal by the hook alone ([`Detection::ByHook`]). The event then reaches the
    /// terminal's monitor only if the line names that monitor's adapter, or names none (a hook
    /// client from a build before lines named their adapter).
    ///
    /// `process` ran the hook, if that is known. A hook that may have run outside the terminal it names is evidence of an
    /// agent there only when the foreground process ran it.
    fn on_hook(
        &mut self,
        terminal: TerminalId,
        adapter: Option<&AdapterId>,
        process: Option<AgentProcess>,
        json: Vec<u8>,
    ) {
        let Some(t) = self.terminals.get_mut(&terminal) else {
            return;
        };
        let first = match &t.hook {
            HookSource::None => true,
            HookSource::Legacy => adapter.is_some(),
            HookSource::Named(id) => Some(id) != adapter,
        };
        // A hook can arrive before the next tick sees a new session lock.
        let refresh = t.tracks_open_files(&self.adapters);
        if first
            && let Some(id) = adapter
            && (!self.adapters.iter().any(|a| a.id == *id)
                || t.agent
                    .as_ref()
                    .is_some_and(|a| a.latest.is_local() && self.adapters[a.adapter].id != *id))
        {
            return;
        }
        let changed = (refresh || (first && !t.matched)) && self.resolve_foreground(terminal);
        let Some(t) = self.terminals.get_mut(&terminal) else {
            return;
        };
        let front = t.foreground.as_ref().map(|p| AgentProcess {
            pid: p.pid,
            start_ticks: p.start_ticks,
        });
        let own_process = process.is_some() && process == front;
        let shared = self
            .adapters
            .iter()
            .any(|a| Some(&a.id) == adapter && a.shared_hooks);
        if first && (own_process || !shared) {
            t.hook = adapter
                .cloned()
                .map_or(HookSource::Legacy, HookSource::Named);
        }
        if first || changed {
            self.detect(terminal, changed);
        }
        if let Some(id) = adapter {
            let ours = self
                .terminals
                .get(&terminal)
                .and_then(|t| t.agent.as_ref())
                .is_some_and(|a| self.adapters[a.adapter].id == *id);
            if !ours {
                tracing::debug!(adapter = %id, "hook for another adapter's terminal dropped");
                return;
            }
        }
        self.feed(terminal, AgentInput::Hook { json, own_process });
    }

    /// Tells the monitors that name the same session as another terminal's. The one that named it last is told only if
    /// another still names it then, so it gives way to one that knows better.
    fn settle_sessions(&mut self) {
        let named: Vec<(TerminalId, usize, AgentSessionId)> = self
            .terminals
            .iter_mut()
            .filter_map(|(&id, t)| {
                let a = t.agent.as_mut()?;
                let new = std::mem::take(&mut a.named_now);
                Some((id, a.adapter, a.session.clone().filter(|_| new)?))
            })
            .collect();
        for (terminal, adapter, session) in named {
            for other in self.others_with(terminal, adapter, &session) {
                self.session_elsewhere(other, &session);
            }
            if !self.others_with(terminal, adapter, &session).is_empty() {
                self.session_elsewhere(terminal, &session);
            }
        }
    }

    /// The other terminals whose monitor of `adapter` names `session`.
    fn others_with(
        &self,
        terminal: TerminalId,
        adapter: usize,
        session: &AgentSessionId,
    ) -> Vec<TerminalId> {
        let names = |t: &Terminal| {
            let a = t.agent.as_ref();
            a.is_some_and(|a| a.adapter == adapter && a.session.as_ref() == Some(session))
        };
        let others = self.terminals.iter().filter(|(id, _)| **id != terminal);
        others
            .filter(|(_, t)| names(t))
            .map(|(id, _)| *id)
            .collect()
    }

    fn session_elsewhere(&mut self, terminal: TerminalId, session: &AgentSessionId) {
        self.feed(terminal, AgentInput::SessionElsewhere(session.clone()));
        if let Some(t) = self.terminals.get_mut(&terminal)
            && t.agent.as_ref().is_some_and(|a| a.session.is_none())
        {
            // It never had it, so nothing for that session goes there any more.
            t.named = None;
        }
    }

    /// Hands `input` to `terminal`'s monitor, if it has one (behind its waiting inputs, if any).
    fn feed(&mut self, terminal: TerminalId, input: AgentInput) {
        let pace = Pace {
            budget: self.budget,
            clock: &*self.clock,
        };
        if let Some(t) = self.terminals.get_mut(&terminal) {
            let driven = drive(&*self.sink, terminal, t, pace, VecDeque::from([input]));
            wait_behind(&mut self.deferred, terminal, driven);
        }
    }

    /// Polls the watches of every monitor with no inputs waiting; a waiting one's files are
    /// polled once its queue has run, and lose nothing meanwhile (a watch reads from where it
    /// stopped).
    fn poll_watches(&mut self) {
        let pace = Pace {
            budget: self.budget,
            clock: &*self.clock,
        };
        for (&terminal, t) in &mut self.terminals {
            if t.deferred.is_some() {
                continue;
            }
            let Some(agent) = t.agent.as_mut() else {
                continue;
            };
            let inputs: VecDeque<AgentInput> =
                agent.watches.iter_mut().flat_map(Watch::poll).collect();
            if !inputs.is_empty() {
                let driven = drive(&*self.sink, terminal, t, pace, inputs);
                wait_behind(&mut self.deferred, terminal, driven);
            }
        }
    }

    fn tick(&mut self) {
        self.refresh_open_files();
        self.watch_execs();
        self.look_behind_shells();
        self.check_agents_aside();
        let pace = Pace {
            budget: self.budget,
            clock: &*self.clock,
        };
        for (&terminal, t) in &mut self.terminals {
            if t.agent.is_some() {
                let driven = drive(
                    &*self.sink,
                    terminal,
                    t,
                    pace,
                    VecDeque::from([AgentInput::Tick]),
                );
                wait_behind(&mut self.deferred, terminal, driven);
            }
        }
    }
}
