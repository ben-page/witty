//! The tray helper: a headless process (`jetty-tray`) the server keeps running once a window has opened.
//! A window with a workspace attaching starts it when none is running. A helper process that ends
//! unsuccessfully (an error, a panic, a signal), or whose connection the server dropped, is started again at
//! once. One that said goodbye is started again only when the file turns the tray or notifications back on, or,
//! while the file wants a helper, when a window arrives that names a D-Bus session bus (any address: on systemd it
//! is the same path in every login). The goodbye means the helper found nothing to serve, most often no bus, and
//! a window that names one is evidence it may exist now. A window that names a bus while a launch runs, and that
//! launch then says goodbye, revives it too. The cost: with no tray host and notifications off, each window can
//! start a helper that says goodbye again, at most [`RespawnBudget`]'s launches.
//!
//! While a tray is attached (the server's own launch, or a `jetty-tray` started by hand) no helper is launched:
//! the router counts tray connections in and out. A tray leaving launches nothing itself; the next launch rule
//! that fires does (a window with a workspace attaching, the file turning the helper on, a failed end, a revival).
//! The exception: a launch owed by the end of the server's own launch while a tray was attached is tried when the
//! next tray leaves, since the router may hear the process end before its connection's.
//!
//! Every launch is given the session bus address of the latest window that sent one, so a server that outlives a
//! login session starts the helper on the current login's bus. A running helper is never restarted for a new
//! address: it may serve another, still-live login. Launches are bounded by [`RespawnBudget`].

use std::collections::VecDeque;
use std::io;
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;

use crate::router::RouterMsg;

/// Launches the tray helper.
///
/// Contract: returns once the helper is spawned and never waits for it; it is
/// called on the router thread. When the helper process ends, the launcher
/// calls [`HelperExit::ended`] once, from any thread. A launcher that never
/// reports leaves the helper counted as running, so it is not started again.
pub trait HelperLauncher: Send + Sync {
    /// Starts the helper; `exit` reports its end. `session_bus` is the D-Bus session bus address of the latest
    /// window that sent one; the helper connects to it. `None`: no window has sent one, and the helper keeps the
    /// server's own environment.
    ///
    /// # Errors
    /// The I/O error from spawning it (a missing binary, say).
    fn launch(&self, exit: HelperExit, session_bus: Option<&str>) -> io::Result<()>;
}

/// How the helper process ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HelperEnd {
    /// A successful exit: it said goodbye, or its server went away.
    Exited,
    /// An unsuccessful end: a non-zero exit, a panic or a signal.
    Failed {
        /// What happened, as the launcher saw it, for the log.
        how: String,
    },
}

impl From<io::Result<ExitStatus>> for HelperEnd {
    fn from(status: io::Result<ExitStatus>) -> Self {
        match status {
            Ok(s) if s.success() => Self::Exited,
            Ok(s) => Self::Failed { how: s.to_string() },
            Err(e) => Self::Failed {
                how: format!("could not wait for it: {e}"),
            },
        }
    }
}

/// Reports the end of one launched helper process to the server.
pub struct HelperExit {
    tx: Sender<RouterMsg>,
    launch: u64,
}

impl HelperExit {
    /// The helper process ended as `end` says.
    pub fn ended(self, end: impl Into<HelperEnd>) {
        // A server that is gone no longer cares.
        let _ = self
            .tx
            .send(RouterMsg::HelperEnded(self.launch, end.into()));
    }
}

/// Most launches allowed within `Intervals::helper_window`.
pub(crate) const HELPER_RESPAWNS: usize = 3;

/// Bounds how often the helper is launched: at most [`HELPER_RESPAWNS`]
/// within `Intervals::helper_window`, so a helper that dies at once is not started
/// forever.
#[derive(Debug)]
pub(crate) struct RespawnBudget {
    /// The span [`HELPER_RESPAWNS`] launches are counted over.
    window: Duration,
    taken: VecDeque<Instant>,
}

impl RespawnBudget {
    pub(crate) fn new(window: Duration) -> Self {
        Self {
            window,
            taken: VecDeque::new(),
        }
    }

    /// Takes one launch at `now` if the window has room; `false` when it is
    /// full.
    pub(crate) fn try_take(&mut self, now: Instant) -> bool {
        while let Some(&first) = self.taken.front() {
            if now.saturating_duration_since(first) >= self.window {
                self.taken.pop_front();
            } else {
                break;
            }
        }
        if self.taken.len() >= HELPER_RESPAWNS {
            return false;
        }
        self.taken.push_back(now);
        true
    }
}

/// What the helper's process is doing. `restart` is owed only while a process runs, so no other state holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Process {
    /// No process runs and none said goodbye: the next launch rule that fires starts one.
    NotRunning,
    /// The process of this launch runs. `restart`: start another when it ends.
    Running { launch: u64, restart: bool },
    /// The process of this launch runs and said goodbye. `restart`: the file wanted a helper meanwhile, or the
    /// connection was dropped; it only counts once a goodbye is forgotten.
    RunningAfterGoodbye { launch: u64, restart: bool },
    /// No process runs and the last one said goodbye: not started again until the file wants it.
    Left,
}

impl Process {
    fn said_goodbye(self) -> Self {
        match self {
            Self::NotRunning => Self::Left,
            Self::Running { launch, restart } => Self::RunningAfterGoodbye { launch, restart },
            gone @ (Self::RunningAfterGoodbye { .. } | Self::Left) => gone,
        }
    }

    /// The goodbye is forgotten; `owe_restart` marks a running process to be replaced when it ends.
    fn forgot_goodbye(self, owe_restart: bool) -> Self {
        match self {
            Self::RunningAfterGoodbye { launch, restart } | Self::Running { launch, restart } => {
                Self::Running {
                    launch,
                    restart: restart || owe_restart,
                }
            }
            Self::Left | Self::NotRunning => Self::NotRunning,
        }
    }

    /// A running process is to be replaced when it ends.
    fn owing_restart(self) -> Self {
        match self {
            Self::Running { launch, .. } => Self::Running {
                launch,
                restart: true,
            },
            Self::RunningAfterGoodbye { launch, .. } => Self::RunningAfterGoodbye {
                launch,
                restart: true,
            },
            other => other,
        }
    }
}

/// The tray connections attached: the server's own launch's and any started by hand.
#[derive(Debug, Default)]
struct Trays {
    attached: usize,
    /// A launch owed by the end of this server's own launch waits for the next tray to leave.
    launch_on_detach: bool,
}

/// The router's view of the helper: whom to launch, whether a window has
/// wanted it, what its process is doing, and the launch budget.
pub(crate) struct Helper {
    launcher: Option<Arc<dyn HelperLauncher>>,
    tx: Sender<RouterMsg>,
    /// A window with a workspace has attached.
    window_attached_once: bool,
    /// What the process is doing; after a goodbye it is not started again until the file wants it
    /// ([`Helper::file_wants_changed`]).
    process: Process,
    /// The D-Bus session bus address of the latest window that sent one; each launch is given it.
    session_bus: Option<String>,
    /// A window named a session bus since the latest launch started.
    bus_named_since_launch: bool,
    /// The last `helper_wanted` seen (the file's `[tray]`/`[notifications]` state), seeded at start.
    file_wants: bool,
    launches: u64,
    budget: RespawnBudget,
    trays: Trays,
}

impl Helper {
    pub(crate) fn new(
        launcher: Option<Arc<dyn HelperLauncher>>,
        tx: Sender<RouterMsg>,
        file_wants: bool,
        window: Duration,
    ) -> Self {
        Self {
            launcher,
            tx,
            window_attached_once: false,
            process: Process::NotRunning,
            session_bus: None,
            bus_named_since_launch: false,
            file_wants,
            launches: 0,
            budget: RespawnBudget::new(window),
            trays: Trays::default(),
        }
    }

    /// A window with a workspace attached: starts the helper unless one is
    /// running, it said goodbye or a tray is attached, so a launch that
    /// failed, or a helper that exited, is tried again.
    pub(crate) fn window_attached(&mut self, now: Instant) {
        self.window_attached_once = true;
        self.ensure(now);
    }

    /// A window attached, as a workspace window or an Overview-only one, and said which D-Bus session bus it
    /// has (`None`: it sent none).
    ///
    /// An address replaces the remembered one; `None` changes nothing. A running helper is left alone (it may
    /// serve another, still-live login). While the file wants a helper, an address forgets a goodbye whatever the
    /// address is (on systemd it is the same path in every login): the helper started, and so said goodbye,
    /// because it found nothing to serve, most often no bus, and a window that names a bus is evidence one may
    /// exist now. The helper is started now, or when the process that said goodbye ends.
    pub(crate) fn session_bus_seen(&mut self, now: Instant, session_bus: Option<&str>) {
        let Some(bus) = session_bus else { return };
        self.session_bus = Some(bus.to_owned());
        self.bus_named_since_launch = true;
        if self.file_wants
            && matches!(
                self.process,
                Process::RunningAfterGoodbye { .. } | Process::Left
            )
        {
            self.process = self.process.forgot_goodbye(true);
            self.ensure(now);
        }
    }

    /// The helper said goodbye. If a window named a bus since that launch started, the goodbye may predate it
    /// (the launch found no bus, then the window's login came up): it is not kept, and the helper is started
    /// again when the process ends.
    pub(crate) fn said_goodbye(&mut self) {
        if self.file_wants && self.bus_named_since_launch {
            self.process = self.process.owing_restart();
            return;
        }
        self.process = self.process.said_goodbye();
    }

    /// A reload says whether the file wants a helper (`on`: `[tray]` or `[notifications]` enabled). Only the
    /// change from off to on counts, not a reload that leaves it on. It forgets the goodbye, and launches a
    /// helper if a window with a workspace is open (`window_open`); otherwise the next window starts it.
    /// `JETTY_TRAY=0` (no launcher) still wins.
    pub(crate) fn file_wants_changed(&mut self, on: bool, window_open: bool, now: Instant) {
        if std::mem::replace(&mut self.file_wants, on) || !on {
            return;
        }
        self.process = self.process.forgot_goodbye(window_open);
        if window_open {
            self.ensure(now);
        }
    }

    /// A tray connection attached: the server's own launch or one started by hand. While any is attached no
    /// helper is launched.
    pub(crate) fn tray_attached(&mut self) {
        self.trays.attached += 1;
    }

    /// A tray connection left (a goodbye, a hang-up, or the server let it go). It launches nothing itself: the
    /// next launch rule that fires does. The one exception is a launch owed by the end of this server's own
    /// launch while a tray was attached ([`Helper::ended`]): it is tried at the next tray's leaving, once.
    pub(crate) fn tray_detached(&mut self, now: Instant) {
        self.trays.attached = self.trays.attached.saturating_sub(1);
        if std::mem::take(&mut self.trays.launch_on_detach) {
            self.ensure(now);
        }
    }

    /// The server is exiting: nothing is launched from here on, not even by a tray leaving as its connection is
    /// closed.
    pub(crate) fn server_exiting(&mut self) {
        self.launcher = None;
    }

    /// The server dropped the helper's connection (its queue refused a message). The process notices and exits,
    /// and that clean exit alone would not start it again: so it is started when it ends, unless it said goodbye.
    pub(crate) fn connection_dropped(&mut self) {
        if let Process::Running { launch, .. } = self.process {
            self.process = Process::Running {
                launch,
                restart: true,
            };
        }
    }

    /// Launch `launch`'s process ended; one that failed, or that owed a restart, is started again at once. While
    /// a tray is attached that launch waits for the next tray to leave ([`Helper::tray_detached`]): the router
    /// may hear the process end before its connection's, so the tray still counted is most likely its own.
    pub(crate) fn ended(&mut self, launch: u64, end: HelperEnd, now: Instant) {
        let (restart, next) = match self.process {
            Process::Running { launch: l, restart } if l == launch => {
                (restart, Process::NotRunning)
            }
            Process::RunningAfterGoodbye { launch: l, restart } if l == launch => {
                (restart, Process::Left)
            }
            _ => return,
        };
        self.process = next;
        let owed = match end {
            HelperEnd::Exited => {
                tracing::info!("tray helper exited");
                restart
            }
            HelperEnd::Failed { how } => {
                tracing::warn!(%how, "tray helper ended unexpectedly");
                true
            }
        };
        if owed {
            self.trays.launch_on_detach = self.trays.attached > 0;
            self.ensure(now);
        }
    }

    /// Launches if wanted, not running, no goodbye, no tray attached, and the budget allows (a refusal is
    /// logged); a launch error counts against the budget too.
    fn ensure(&mut self, now: Instant) {
        let Some(launcher) = &self.launcher else {
            return;
        };
        if !self.window_attached_once || self.process != Process::NotRunning {
            return;
        }
        if self.trays.attached > 0 {
            tracing::debug!(
                trays = self.trays.attached,
                "a tray is attached; not starting the tray helper"
            );
            return;
        }
        if !self.budget.try_take(now) {
            tracing::warn!("tray helper keeps failing; not starting it again for now");
            return;
        }
        self.launches += 1;
        self.bus_named_since_launch = false;
        let exit = HelperExit {
            tx: self.tx.clone(),
            launch: self.launches,
        };
        match launcher.launch(exit, self.session_bus.as_deref()) {
            Ok(()) => {
                self.process = Process::Running {
                    launch: self.launches,
                    restart: false,
                };
            }
            Err(e) => tracing::warn!(error = %e, "could not start the tray helper"),
        }
    }
}

#[cfg(test)]
mod tests;
