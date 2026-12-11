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
        }
    }

    /// A window with a workspace attached: starts the helper unless one is
    /// running or it said goodbye, so a launch that failed, or a helper that
    /// exited, is tried again.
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

    /// Launch `launch`'s process ended; one that failed is started again at
    /// once.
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
        match end {
            HelperEnd::Exited => {
                tracing::info!("tray helper exited");
                if restart {
                    self.ensure(now);
                }
            }
            HelperEnd::Failed { how } => {
                tracing::warn!(%how, "tray helper ended unexpectedly");
                self.ensure(now);
            }
        }
    }

    /// Launches if wanted, not running, no goodbye, and the budget allows (a
    /// refusal is logged); a launch error counts against the budget too.
    fn ensure(&mut self, now: Instant) {
        let Some(launcher) = &self.launcher else {
            return;
        };
        if !self.window_attached_once || self.process != Process::NotRunning {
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
mod tests {
    use super::*;
    use crossbeam_channel::{Receiver, unbounded};
    use std::sync::Mutex;

    /// The window the tests give the launch budget.
    const WINDOW: Duration = Duration::from_secs(600);

    /// Counts launches, records each one's address and keeps its exit reporter; refuses to launch
    /// while `fail` is set.
    #[derive(Default)]
    struct Fake {
        launched: Mutex<usize>,
        buses: Mutex<Vec<Option<String>>>,
        exits: Mutex<Vec<HelperExit>>,
        fail: Mutex<bool>,
    }

    impl HelperLauncher for Fake {
        fn launch(&self, exit: HelperExit, session_bus: Option<&str>) -> io::Result<()> {
            if *self.fail.lock().unwrap() {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            *self.launched.lock().unwrap() += 1;
            self.buses
                .lock()
                .unwrap()
                .push(session_bus.map(str::to_owned));
            self.exits.lock().unwrap().push(exit);
            Ok(())
        }
    }

    impl Fake {
        fn launches(&self) -> usize {
            *self.launched.lock().unwrap()
        }
        /// The address each launch was given, in order.
        fn buses(&self) -> Vec<Option<String>> {
            self.buses.lock().unwrap().clone()
        }
        fn fail(&self, on: bool) {
            *self.fail.lock().unwrap() = on;
        }
    }

    fn helper() -> (Helper, Arc<Fake>, Receiver<RouterMsg>) {
        helper_seeded(false)
    }

    /// A helper whose file wanted it at start as `wanted`.
    fn helper_seeded(wanted: bool) -> (Helper, Arc<Fake>, Receiver<RouterMsg>) {
        let fake = Arc::new(Fake::default());
        let (tx, rx) = unbounded();
        (
            Helper::new(Some(fake.clone()), tx, wanted, WINDOW),
            fake,
            rx,
        )
    }

    /// Ends the latest launch as `end`, delivered the way the router hears it.
    fn end_latest(
        h: &mut Helper,
        fake: &Fake,
        rx: &Receiver<RouterMsg>,
        end: HelperEnd,
        now: Instant,
    ) {
        let exit = fake.exits.lock().unwrap().pop().expect("a launch");
        exit.ended(end);
        let Ok(RouterMsg::HelperEnded(launch, end)) = rx.try_recv() else {
            panic!("no HelperEnded");
        };
        h.ended(launch, end, now);
    }

    /// A window with a workspace attaching with `bus`, as the router reports it.
    fn attach(h: &mut Helper, bus: Option<&str>, now: Instant) {
        h.session_bus_seen(now, bus);
        h.window_attached(now);
    }

    fn failed() -> HelperEnd {
        HelperEnd::Failed {
            how: "signal: 9 (SIGKILL)".into(),
        }
    }

    #[test]
    fn a_goodbye_with_nothing_running_owes_no_restart() {
        let (mut h, fake, rx) = helper_seeded(true);
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        h.session_bus_seen(t0, Some("unix:path=/b"));
        h.said_goodbye();
        assert_eq!(fake.launches(), 1, "nothing is started by the goodbye");
        h.window_attached(t0);
        assert_eq!(fake.launches(), 2, "the goodbye was not kept");
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 2, "no restart was owed");
    }

    #[test]
    fn a_bus_named_while_the_leaving_helper_runs_restarts_it_once() {
        let (mut h, fake, rx) = helper_seeded(true);
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        h.said_goodbye();
        h.session_bus_seen(t0, Some("unix:path=/b"));
        assert_eq!(fake.launches(), 1, "the leaving helper still runs");
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 2, "started again when it ended");
        assert_eq!(fake.buses()[1], Some("unix:path=/b".to_owned()));
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 2, "once");
    }

    #[test]
    fn turning_the_file_on_with_a_window_open_restarts_a_running_helper_when_it_ends() {
        let (mut h, fake, rx) = helper_seeded(false);
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        h.file_wants_changed(true, true, t0);
        assert_eq!(fake.launches(), 1, "the running helper is left alone");
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 2, "started again when it ended");
    }

    #[test]
    fn the_first_launch_gets_the_windows_address() {
        let (mut h, fake, _rx) = helper();
        attach(&mut h, Some("unix:path=/a"), Instant::now());
        assert_eq!(fake.buses(), [Some("unix:path=/a".to_owned())]);
    }

    #[test]
    fn a_launch_without_any_address_gets_none() {
        let (mut h, fake, _rx) = helper();
        attach(&mut h, None, Instant::now());
        assert_eq!(fake.buses(), [None]);
    }

    #[test]
    fn the_latest_address_is_used_at_the_next_launch_and_none_keeps_it() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        attach(&mut h, Some("unix:path=/b"), t0);
        end_latest(&mut h, &fake, &rx, failed(), t0);
        attach(&mut h, None, t0);
        end_latest(&mut h, &fake, &rx, failed(), t0 + Duration::from_secs(1));
        assert_eq!(
            fake.buses(),
            [
                Some("unix:path=/a".to_owned()),
                Some("unix:path=/b".to_owned()),
                Some("unix:path=/b".to_owned())
            ],
            "a later window's address replaces the first; a window without one leaves it"
        );
    }

    #[test]
    fn a_running_helper_is_not_started_again_for_a_new_address() {
        let (mut h, fake, _rx) = helper();
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        attach(&mut h, Some("unix:path=/b"), t0);
        assert_eq!(fake.launches(), 1);
    }

    /// A helper started with `/a` that said goodbye and ended.
    fn goodbye_with_a() -> (Helper, Arc<Fake>, Receiver<RouterMsg>, Instant) {
        let (mut h, fake, rx) = helper_seeded(true);
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        (h, fake, rx, t0)
    }

    #[test]
    fn a_window_with_a_different_address_revives_a_helper_that_said_goodbye() {
        let (mut h, fake, _rx, t0) = goodbye_with_a();
        attach(&mut h, Some("unix:path=/b"), t0 + Duration::from_secs(1));
        assert_eq!(
            fake.buses(),
            [
                Some("unix:path=/a".to_owned()),
                Some("unix:path=/b".to_owned())
            ]
        );
    }

    #[test]
    fn a_window_with_the_same_address_revives_it_too() {
        // On systemd the bus path is the same in every login, so the address cannot decide.
        let (mut h, fake, _rx, t0) = goodbye_with_a();
        attach(&mut h, Some("unix:path=/a"), t0 + Duration::from_secs(1));
        assert_eq!(
            fake.buses(),
            [
                Some("unix:path=/a".to_owned()),
                Some("unix:path=/a".to_owned())
            ]
        );
    }

    #[test]
    fn a_window_with_no_address_does_not_revive_it() {
        let (mut h, fake, _rx, t0) = goodbye_with_a();
        attach(&mut h, None, t0 + Duration::from_secs(1));
        assert_eq!(fake.launches(), 1);
    }

    #[test]
    fn a_window_that_names_a_bus_while_a_launch_runs_revives_it_when_it_says_goodbye() {
        let (mut h, fake, rx) = helper_seeded(true);
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        attach(&mut h, Some("unix:path=/b"), t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 2, "started again when it ended");
    }

    #[test]
    fn a_goodbye_with_no_window_naming_a_bus_since_the_launch_stays() {
        let (mut h, fake, rx) = helper_seeded(true);
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        attach(&mut h, None, t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 1);
    }

    #[test]
    fn a_window_naming_a_bus_before_the_launch_does_not_count_for_its_goodbye() {
        let (mut h, fake, rx) = helper_seeded(true);
        let t0 = Instant::now();
        h.session_bus_seen(t0, Some("unix:path=/a"));
        h.window_attached(t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 1);
    }

    #[test]
    fn a_window_naming_a_bus_during_a_launch_does_not_revive_when_the_file_does_not_want_one() {
        let (mut h, fake, rx) = helper_seeded(false);
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        attach(&mut h, Some("unix:path=/b"), t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 1);
    }

    #[test]
    fn a_different_address_does_not_revive_it_when_the_file_does_not_want_a_helper() {
        let (mut h, fake, rx) = helper_seeded(false);
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        attach(&mut h, Some("unix:path=/b"), t0 + Duration::from_secs(1));
        assert_eq!(fake.launches(), 1);
    }

    #[test]
    fn a_different_address_while_the_goodbye_process_still_runs_launches_when_it_ends() {
        let (mut h, fake, rx) = helper_seeded(true);
        let t0 = Instant::now();
        attach(&mut h, Some("unix:path=/a"), t0);
        h.said_goodbye();
        attach(&mut h, Some("unix:path=/b"), t0);
        assert_eq!(fake.launches(), 1, "the old process still runs");
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(
            fake.buses(),
            [
                Some("unix:path=/a".to_owned()),
                Some("unix:path=/b".to_owned())
            ]
        );
    }

    #[test]
    fn a_revival_still_obeys_the_respawn_budget() {
        let (mut h, fake, rx) = helper_seeded(true);
        let t0 = Instant::now();
        for (i, bus) in ["a", "b", "c", "d"].into_iter().enumerate() {
            let t = t0 + Duration::from_secs(i as u64);
            attach(&mut h, Some(bus), t);
            h.said_goodbye();
            if fake.launches() == i + 1 {
                end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t);
            }
        }
        assert_eq!(fake.launches(), HELPER_RESPAWNS, "the fourth is refused");
    }

    #[test]
    fn a_goodbye_from_a_launch_without_an_address_is_revived_by_any_address() {
        let (mut h, fake, rx) = helper_seeded(true);
        let t0 = Instant::now();
        attach(&mut h, None, t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        attach(&mut h, Some("unix:path=/a"), t0);
        assert_eq!(fake.buses(), [None, Some("unix:path=/a".to_owned())]);
    }

    #[test]
    fn nothing_launches_before_a_window_attaches() {
        let (mut h, fake, _rx) = helper();
        h.ended(1, failed(), Instant::now());
        assert_eq!(fake.launches(), 0);
        h.window_attached(Instant::now());
        assert_eq!(fake.launches(), 1, "the first window starts it");
    }

    #[test]
    fn a_running_helper_is_not_started_again_by_windows() {
        let (mut h, fake, _rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        h.window_attached(t0 + Duration::from_secs(1));
        assert_eq!(fake.launches(), 1);
    }

    #[test]
    fn a_failed_end_is_restarted_at_once_within_the_budget() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        for s in 1..=3 {
            end_latest(&mut h, &fake, &rx, failed(), t0 + Duration::from_secs(s));
        }
        assert_eq!(fake.launches(), 3, "the budget is three per window");
    }

    #[test]
    fn a_clean_exit_waits_for_the_next_window() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 1, "not at once");
        h.window_attached(t0 + Duration::from_secs(1));
        assert_eq!(fake.launches(), 2, "the next window starts it");
    }

    #[test]
    fn a_failed_launch_is_retried_by_the_next_window() {
        let (mut h, fake, _rx) = helper();
        let t0 = Instant::now();
        fake.fail(true);
        h.window_attached(t0);
        fake.fail(false);
        assert_eq!(fake.launches(), 0);
        h.window_attached(t0 + Duration::from_secs(1));
        assert_eq!(fake.launches(), 1, "retried");
    }

    #[test]
    fn after_goodbye_nothing_starts_it() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, failed(), t0);
        h.window_attached(t0 + Duration::from_secs(1));
        assert_eq!(fake.launches(), 1);
    }

    #[test]
    fn a_stale_launchs_end_is_ignored() {
        let (mut h, fake, _rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        h.ended(99, failed(), t0);
        h.window_attached(t0);
        assert_eq!(fake.launches(), 1, "launch 1 still counts as running");
    }

    #[test]
    fn file_wants_restarts_a_helper_that_said_goodbye_once() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        h.file_wants_changed(false, true, t0);
        assert_eq!(fake.launches(), 1, "off launches nothing");
        h.file_wants_changed(true, true, t0);
        assert_eq!(fake.launches(), 2, "back on after the goodbye");
        h.file_wants_changed(true, true, t0);
        assert_eq!(fake.launches(), 2, "once per change");
    }

    #[test]
    fn a_helper_the_server_dropped_is_started_again() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        h.connection_dropped();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 2, "started again when it ended");
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 2, "a plain clean exit still waits");
    }

    #[test]
    fn a_dropped_helper_that_said_goodbye_is_not_started() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        h.said_goodbye();
        h.connection_dropped();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 1);
    }

    #[test]
    fn a_helper_dropped_again_and_again_is_stopped_by_the_budget() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        for s in 1..=HELPER_RESPAWNS as u64 {
            h.connection_dropped();
            end_latest(
                &mut h,
                &fake,
                &rx,
                HelperEnd::Exited,
                t0 + Duration::from_secs(s),
            );
        }
        assert_eq!(
            fake.launches(),
            HELPER_RESPAWNS,
            "the fourth launch is refused"
        );
    }

    #[test]
    fn a_dropped_helper_that_then_failed_is_started_once() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        h.connection_dropped();
        end_latest(&mut h, &fake, &rx, failed(), t0);
        assert_eq!(fake.launches(), 2);
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 2, "no second launch from the stale drop");
    }

    #[test]
    fn a_reload_that_leaves_it_on_is_not_a_change() {
        let (mut h, fake, rx) = helper_seeded(true);
        let t0 = Instant::now();
        h.window_attached(t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        h.file_wants_changed(true, true, t0);
        h.file_wants_changed(true, true, t0);
        assert_eq!(fake.launches(), 1, "on at start and still on");
        h.file_wants_changed(false, true, t0);
        h.file_wants_changed(true, true, t0);
        assert_eq!(fake.launches(), 2, "off, then on again");
    }

    #[test]
    fn file_wants_with_no_window_open_leaves_the_launch_to_the_next_window() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        h.said_goodbye();
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        h.file_wants_changed(true, false, t0);
        assert_eq!(fake.launches(), 1, "no window is open");
        h.window_attached(t0);
        assert_eq!(fake.launches(), 2, "the goodbye was forgotten");
    }

    #[test]
    fn file_wants_before_the_goodbye_process_ends_launches_when_it_does() {
        let (mut h, fake, rx) = helper();
        let t0 = Instant::now();
        h.window_attached(t0);
        h.said_goodbye();
        h.file_wants_changed(true, true, t0);
        assert_eq!(fake.launches(), 1, "the old process still runs");
        end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
        assert_eq!(fake.launches(), 2, "started when it ended");
    }

    #[test]
    fn file_wants_without_a_launcher_launches_nothing() {
        let (tx, _rx) = unbounded();
        let mut h = Helper::new(None, tx, false, WINDOW);
        h.window_attached(Instant::now());
        h.said_goodbye();
        h.file_wants_changed(true, true, Instant::now());
    }

    #[test]
    fn no_launcher_launches_nothing() {
        let (tx, _rx) = unbounded();
        let mut h = Helper::new(None, tx, false, WINDOW);
        h.window_attached(Instant::now());
        h.ended(1, failed(), Instant::now());
    }

    #[cfg(unix)]
    #[test]
    fn exit_statuses_map_to_ends() {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            HelperEnd::from(Ok(ExitStatus::from_raw(0))),
            HelperEnd::Exited
        );
        for raw in [1 << 8, 101 << 8, 9] {
            assert!(
                matches!(
                    HelperEnd::from(Ok(ExitStatus::from_raw(raw))),
                    HelperEnd::Failed { .. }
                ),
                "raw status {raw}"
            );
        }
        assert!(matches!(
            HelperEnd::from(Err(io::Error::other("x"))),
            HelperEnd::Failed { .. }
        ));
    }

    #[test]
    fn respawn_budget_allows_three_per_window() {
        let mut b = RespawnBudget::new(WINDOW);
        let t0 = Instant::now();
        assert!(b.try_take(t0));
        assert!(b.try_take(t0 + Duration::from_secs(10)));
        assert!(b.try_take(t0 + Duration::from_secs(20)));
        assert!(
            !b.try_take(t0 + Duration::from_secs(30)),
            "a fourth within the window"
        );
        assert!(!b.try_take(t0 + Duration::from_secs(599)));
        // The first launch has left the window.
        assert!(b.try_take(t0 + Duration::from_secs(600)));
        assert!(!b.try_take(t0 + Duration::from_secs(601)));
    }
}
