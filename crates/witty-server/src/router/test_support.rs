//! The router unit tests' shared fixtures: [`config`], a server that starts
//! scripted terminals and stores nothing; [`RouterHarness`], which drives a
//! router one turn at a time at a `now` the test chooses; and the terminal
//! fakes the panic tests need.

use std::collections::HashMap;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Sender, bounded, never};
use witty_core::{TerminalId, UnixMillis, UnixSeconds, WindowId};
use witty_protocol::{AttachTo, ClientMsg, LaunchSpec, ServerMsg};
use witty_pty::testing::{ScriptedSpawner, TerminalScript};
use witty_term::TermState;
use witty_term::ports::{
    AdoptSpec, PtyError, SharedTerm, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

use super::{Moment, Router, RouterMsg, Wake};
use crate::client::{ClientLink, Hangup, Inbox, Latest, Outgoing, outbox};
use crate::damage::ClientDamage;
use crate::term_op::TermOp;
use crate::{LiveSettings, Orphan, QueueBudget, ServerConfig, TakenOrphans, TerminalKeeper};

/// Bounds a unit test's own wait, so a hang fails instead of stalling.
pub(crate) const LIVENESS: Duration = Duration::from_secs(20);

/// A terminal handle that counts its `kill`s and does nothing else; its
/// `cwd` panics once while `cwd_panics` is armed, and its `kill` panics
/// (once counted) with `kill_panics`.
struct KillCounting {
    state: SharedTerm,
    kills: Arc<AtomicUsize>,
    cwd_panics: Option<Arc<AtomicBool>>,
    kill_panics: bool,
}

/// A [`KillCounting`] handle, and the count of its kills.
pub(crate) fn kill_counting() -> (Box<dyn TerminalIo>, Arc<AtomicUsize>) {
    kill_counting_with(false)
}

/// A [`KillCounting`] handle whose `kill` panics once counted, and the
/// count of its kills.
pub(super) fn kill_panicking() -> (Box<dyn TerminalIo>, Arc<AtomicUsize>) {
    kill_counting_with(true)
}

fn kill_counting_with(kill_panics: bool) -> (Box<dyn TerminalIo>, Arc<AtomicUsize>) {
    let kills = Arc::new(AtomicUsize::new(0));
    let io = KillCounting {
        state: SharedTerm::new(TermState::new(10, 3, 0)),
        kills: Arc::clone(&kills),
        cwd_panics: None,
        kill_panics,
    };
    (Box::new(io), kills)
}

impl TerminalIo for KillCounting {
    fn shared(&self) -> &SharedTerm {
        &self.state
    }
    fn write(&self, _bytes: Vec<u8>) {}
    fn resize(&self, _state: &mut TermState, _cols: u16, _rows: u16) -> Result<(), PtyError> {
        Ok(())
    }
    fn foreground_is_shell(&self) -> bool {
        true
    }
    fn foreground_pid(&self) -> Option<u32> {
        None
    }
    fn shell_pid(&self) -> u32 {
        0
    }
    fn cwd(&self) -> Option<String> {
        assert!(
            !self
                .cwd_panics
                .as_ref()
                .is_some_and(|armed| armed.swap(false, Ordering::SeqCst)),
            "deliberate panic in cwd"
        );
        None
    }
    fn kill(&self) {
        self.kills.fetch_add(1, Ordering::SeqCst);
        assert!(!self.kill_panics, "deliberate panic in kill");
    }
    fn keeper_fds(&self) -> io::Result<(OwnedFd, OwnedFd)> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// What a [`RecordingKeeper`] was asked, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeeperCall {
    Register(TerminalId),
    Close(TerminalId),
}

/// The calls a [`RecordingKeeper`] records.
#[derive(Clone, Default)]
pub(crate) struct KeeperCalls(Arc<parking_lot::Mutex<Vec<KeeperCall>>>);

impl KeeperCalls {
    /// Every call so far, in order.
    pub(crate) fn all(&self) -> Vec<KeeperCall> {
        self.0.lock().clone()
    }

    /// How many times terminal `t` was closed.
    pub(crate) fn closes(&self, t: TerminalId) -> usize {
        self.all()
            .iter()
            .filter(|c| **c == KeeperCall::Close(t))
            .count()
    }
}

/// A keeper that records what it is asked and drops the copies it is given; it [keeps](TerminalKeeper::keeps)
/// the terminals when `.1` says so.
struct RecordingKeeper(KeeperCalls, bool);

impl TerminalKeeper for RecordingKeeper {
    fn register(
        &self,
        id: TerminalId,
        _pid: u32,
        _fds: (std::os::fd::OwnedFd, std::os::fd::OwnedFd),
    ) {
        self.0.0.lock().push(KeeperCall::Register(id));
    }

    fn close(&self, id: TerminalId) {
        self.0.0.lock().push(KeeperCall::Close(id));
    }

    fn take_orphans(&self) -> TakenOrphans {
        TakenOrphans {
            orphans: Vec::new(),
            ended: Vec::new(),
            whole: true,
        }
    }

    fn keeps(&self) -> bool {
        self.1
    }
}

/// Points `cfg` at a recording keeper that does not keep the terminals (its link is down); returns what it
/// records.
pub(crate) fn recording_keeper(cfg: &mut ServerConfig) -> KeeperCalls {
    let calls = KeeperCalls::default();
    cfg.keeper = Arc::new(RecordingKeeper(calls.clone(), false));
    calls
}

/// Points `cfg` at a recording keeper that keeps the terminals, as a keeper whose link is up does; returns what it
/// records.
pub(crate) fn keeping_keeper(cfg: &mut ServerConfig) -> KeeperCalls {
    let calls = KeeperCalls::default();
    cfg.keeper = Arc::new(RecordingKeeper(calls.clone(), true));
    calls
}

/// A configuration that starts scripted terminals and stores nothing
/// ([`ServerConfig::for_tests`]), with a short scrollback, no shell
/// integration, a small selection limit and a one-second re-run wait.
pub(crate) fn config() -> ServerConfig {
    let mut cfg = ServerConfig::for_tests();
    cfg.settings.emulator.scrollback = 10;
    cfg.settings.shell_integration = false;
    cfg.selection_limit = 1024;
    cfg.intervals.rerun_prompt = Duration::from_secs(1);
    cfg
}

/// Starts [`KillCounting`] terminals whose `cwd` panics once after `cwd`
/// is armed.
#[derive(Default)]
pub(super) struct CwdPanicSpawner {
    pub(super) cwd: Arc<AtomicBool>,
}

impl TerminalSpawner for CwdPanicSpawner {
    fn spawn(
        &self,
        _id: TerminalId,
        _spec: SpawnSpec,
        _sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        Ok(Box::new(KillCounting {
            state: SharedTerm::new(TermState::new(10, 3, 0)),
            kills: Arc::new(AtomicUsize::new(0)),
            cwd_panics: Some(Arc::clone(&self.cwd)),
            kill_panics: false,
        }))
    }

    fn adopt(
        &self,
        id: TerminalId,
        _spec: AdoptSpec,
        _sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        Err(PtyError::Io {
            id,
            op: "take over a terminal",
            source: io::ErrorKind::Unsupported.into(),
        })
    }
}

/// What keeps a [`link`] going: the window's inbox, and a way to end its
/// session that only a cut uses.
pub(super) struct LinkGuard {
    _cut: Sender<()>,
    inbox: Option<Inbox>,
}

impl LinkGuard {
    /// Ends the window's session as far as the router can tell: its queue
    /// refuses every message from now on.
    pub(super) fn end_session(&mut self) {
        self.inbox = None;
    }
}

/// A window's link with no connection, whose session thread runs until the
/// link's hangup cuts it, as a session writing to a client that stopped
/// reading runs until its connection is cut. Keep the returned guard alive:
/// it holds the session open however the router drops the link.
pub(super) fn link(w: WindowId, attach: AttachTo) -> (ClientLink, LinkGuard) {
    let (cut, cut_rx) = bounded::<()>(1);
    let session = thread::spawn(move || {
        let _ = cut_rx.recv();
    });
    let (out, inbox) = outbox(QueueBudget::default());
    let hangup = Hangup::new({
        let cut = cut.clone();
        move || {
            let _ = cut.try_send(());
        }
    });
    let link = ClientLink {
        window: w,
        out,
        damage: Arc::new(ClientDamage::new(bounded(1).0)),
        hangup,
        attach,
        launch: None,
        session_bus: None,
        show_overview: false,
        handoff: false,
        session,
    };
    let guard = LinkGuard {
        _cut: cut,
        inbox: Some(inbox),
    };
    (link, guard)
}

/// A window's link with no connection: its session is a thread that ends at
/// once, what the router queues for the window stays in the returned inbox,
/// and each cut of the connection is counted in `cuts`.
pub(super) fn memory_link(
    w: WindowId,
    attach: AttachTo,
    budget: QueueBudget,
    cuts: Arc<AtomicUsize>,
) -> (ClientLink, Inbox) {
    let (out, inbox) = outbox(budget);
    let link = ClientLink {
        window: w,
        out,
        damage: Arc::new(ClientDamage::new(bounded(1).0)),
        hangup: Hangup::new(move || {
            cuts.fetch_add(1, Ordering::SeqCst);
        }),
        attach,
        launch: None,
        session_bus: None,
        show_overview: false,
        handoff: false,
        session: thread::spawn(|| {}),
    };
    (link, inbox)
}

/// A router of [`config`].
pub(super) fn router() -> Router {
    router_of(config())
}

/// A router of [`config`] starting terminals with `spawner`.
pub(super) fn router_with(spawner: Arc<dyn TerminalSpawner>) -> Router {
    let mut cfg = config();
    cfg.spawner = spawner;
    router_of(cfg)
}

/// A router of `cfg`.
pub(super) fn router_of(cfg: ServerConfig) -> Router {
    router_and_inbox(cfg).0
}

/// A router of `cfg`, and a sender into its inbox.
pub(super) fn router_and_inbox(cfg: ServerConfig) -> (Router, Sender<RouterMsg>) {
    router_at(cfg, Moment::read())
}

/// A router of `cfg` started at `now`, and a sender into its inbox.
fn router_at(cfg: ServerConfig, now: Moment) -> (Router, Sender<RouterMsg>) {
    let tx = cfg.inbox.sender();
    let r = Router::new(
        cfg,
        now,
        never(),
        Arc::new(crate::latency::KeyStamps::new(false)),
    )
    .expect("router");
    (r, tx)
}

/// The fixed instant [`RouterHarness::at`] counts from.
static BASE: LazyLock<Instant> = LazyLock::new(Instant::now);

/// The wall clock at [`BASE`], in seconds since the Unix epoch.
const BASE_UNIX: u64 = 1_800_000_000;

/// A router driven one turn per call, at a `now` the test chooses
/// ([`at`](Self::at)), as `Router::run` drives it, without its wait and its
/// panic containment. Its terminals are scripted ([`terminal`](Self::terminal))
/// and its windows' links have no connection: what the router queues for a
/// window is read back with [`sent`](Self::sent). What the terminals send
/// the router (events, exits) is delivered after each call's turn, in turns
/// at the same `now`, as the loop's next wakes would deliver it.
pub(crate) struct RouterHarness {
    /// The router, for tests that arrange or read its state.
    pub(crate) r: Router,
    /// When the next status and busy poll is due, kept as `Router::run`
    /// keeps it: the poll runs in the first turn at or after it.
    pub(crate) next_poll: Instant,
    scripts: Arc<ScriptedSpawner>,
    budget: QueueBudget,
    inboxes: HashMap<WindowId, Inbox>,
    /// What [`sent`](Self::sent) and [`ops`](Self::ops) took for the other and it has not returned.
    kept_msgs: HashMap<WindowId, Vec<ServerMsg>>,
    kept_ops: HashMap<WindowId, Vec<TermOp>>,
    /// The terminals each window's session was told exited, in order.
    pub(crate) forgotten: Vec<(WindowId, TerminalId)>,
    cuts: HashMap<WindowId, Arc<AtomicUsize>>,
}

impl RouterHarness {
    /// A router of `cfg` started at `at(0)`. `cfg.spawner` is replaced by
    /// the harness's own [`ScriptedSpawner`], so [`terminal`](Self::terminal)
    /// reaches every terminal. A closed window's link has nothing to cut, so
    /// no close watchdog is started.
    pub(crate) fn new(mut cfg: ServerConfig) -> Self {
        let spawner = ScriptedSpawner::new();
        cfg.spawner = spawner.clone();
        let budget = cfg.queue_budget;
        let now = Self::at(0);
        let (mut r, _) = router_at(cfg, now);
        let next_poll = r.status.next_poll_after(now.at);
        r.connections.set_spawn_watchdog(no_watchdog);
        Self {
            r,
            next_poll,
            scripts: spawner,
            budget,
            inboxes: HashMap::new(),
            kept_msgs: HashMap::new(),
            kept_ops: HashMap::new(),
            forgotten: Vec::new(),
            cuts: HashMap::new(),
        }
    }

    /// Window `w` completes its handshake asking for `to`: one turn at the
    /// last turn's `now`.
    pub(crate) fn attach(&mut self, w: u64, to: AttachTo) {
        let w = WindowId::from(w);
        let cuts = Arc::new(AtomicUsize::new(0));
        let (link, inbox) = memory_link(w, to, self.budget, Arc::clone(&cuts));
        self.inboxes.insert(w, inbox);
        self.cuts.insert(w, cuts);
        let now = self.r.now;
        self.msg(RouterMsg::Attach(link), now);
    }

    /// Like [`attach`](Self::attach), the window launched for `launch`.
    pub(crate) fn attach_launching(&mut self, w: u64, to: AttachTo, launch: LaunchSpec) {
        let w = WindowId::from(w);
        let cuts = Arc::new(AtomicUsize::new(0));
        let (mut link, inbox) = memory_link(w, to, self.budget, Arc::clone(&cuts));
        link.launch = Some(Box::new(launch));
        self.inboxes.insert(w, inbox);
        self.cuts.insert(w, cuts);
        let now = self.r.now;
        self.msg(RouterMsg::Attach(link), now);
    }

    /// Window `w` sends `msg`: one turn at `now`.
    pub(crate) fn from(&mut self, w: u64, msg: ClientMsg, now: Moment) {
        self.msg(RouterMsg::FromClient(WindowId::from(w), msg), now);
    }

    /// One turn handling `m` at `now`, then the timers.
    pub(crate) fn msg(&mut self, m: RouterMsg, now: Moment) {
        self.turn(Wake::Msg(m), now);
    }

    /// One turn with no message at `now`: the timers, and the poll if due.
    pub(crate) fn tick(&mut self, now: Moment) {
        self.turn(Wake::Timeout, now);
    }

    /// One turn of `wake` at `now`, then, as `Router::next` would wake the
    /// loop, more turns at the same `now` until nothing waits: a timer turn
    /// first whenever a connection marked overflowed waits to be let go, else
    /// one turn for the next message an aborted upgrade replays, else one for
    /// the next message in the router's inbox (what terminals sent: events,
    /// exits).
    fn turn(&mut self, wake: Wake, now: Moment) {
        let _ = self.r.turn(wake, now, &mut None, &mut self.next_poll);
        loop {
            let wake = if self.r.connections.has_overflowed() {
                Wake::Timeout
            } else if let Some(m) = self.r.takeover.next_replayed() {
                Wake::Msg(m)
            } else if let Some(m) = self.r.starts.deferred.pop_front() {
                Wake::Msg(m)
            } else if let Ok(m) = self.r.rx.try_recv() {
                Wake::Msg(m)
            } else {
                return;
            };
            let _ = self.r.turn(wake, now, &mut None, &mut self.next_poll);
        }
    }

    /// What the router queued for window `w` since the last call, in the
    /// order its session would write it: messages, the coalesced views,
    /// lists and flags where their slot was queued, the last message of a
    /// close, and the `Synced` of a `Sync`. Changes to the shown terminals
    /// and query answers are not messages the router wrote; they are left
    /// out, and ops are kept for [`ops`](Self::ops). Empty for a window the
    /// harness did not attach.
    pub(crate) fn sent(&mut self, w: u64) -> Vec<ServerMsg> {
        self.take_inbox(w);
        self.kept_msgs
            .remove(&WindowId::from(w))
            .unwrap_or_default()
    }

    /// The ops (scrolls and resizes) the router handed window `w`'s session
    /// since the last call, in order, none run: the test runs them as the
    /// session would, or not. The messages met are kept for
    /// [`sent`](Self::sent).
    pub(crate) fn ops(&mut self, w: u64) -> Vec<TermOp> {
        self.take_inbox(w);
        self.kept_ops.remove(&WindowId::from(w)).unwrap_or_default()
    }

    /// Takes all the router queued for window `w`, uncounted as its session
    /// uncounts it.
    fn take_inbox(&mut self, w: u64) {
        let Some(inbox) = self.inboxes.get(&WindowId::from(w)) else {
            return;
        };
        let got = self.kept_msgs.entry(WindowId::from(w)).or_default();
        while let Ok(o) = inbox.rx.try_recv() {
            match o {
                Outgoing::Msg(m) => {
                    inbox.latest.uncount(&m);
                    got.push(m);
                }
                Outgoing::Latest => inbox.latest.take_into(got),
                Outgoing::Close(m) => got.push(m),
                Outgoing::Sync(id) => {
                    let m = ServerMsg::Synced { id };
                    inbox.latest.uncount(&m);
                    got.push(m);
                }
                Outgoing::Query(q) => inbox.latest.uncount_query(&q),
                Outgoing::Op(op) => {
                    inbox.latest.uncount_op();
                    self.kept_ops.entry(WindowId::from(w)).or_default().push(op);
                }
                Outgoing::Show(list) => inbox.latest.uncount_show(list.len()),
                Outgoing::Forget(t) => self.forgotten.push((WindowId::from(w), t)),
            }
        }
    }

    /// What window `w`'s session writes as [`Outgoing::Latest`] (its views,
    /// lists and Overview); `None` for a window the harness did not attach.
    pub(crate) fn latest(&self, w: u64) -> Option<Arc<Latest>> {
        let inbox = self.inboxes.get(&WindowId::from(w))?;
        Some(Arc::clone(&inbox.latest))
    }

    /// How many times the router cut window `w`'s connection; 0 for a window
    /// the harness did not attach.
    pub(crate) fn cuts(&self, w: u64) -> usize {
        self.cuts
            .get(&WindowId::from(w))
            .map_or(0, |c| c.load(Ordering::SeqCst))
    }

    /// The settings file changed to `s`: one turn at `now`, as the loop's
    /// wake for a reload runs it.
    pub(crate) fn reload(&mut self, s: LiveSettings, now: Moment) {
        self.turn(Wake::Live(s), now);
    }

    /// Every spec the router started a terminal with, in order.
    pub(crate) fn specs(&self) -> Vec<(TerminalId, SpawnSpec)> {
        self.scripts.specs()
    }

    /// Every terminal the router took over, in order.
    pub(crate) fn adopted(&self) -> Vec<TerminalId> {
        self.scripts.adopted()
    }

    /// The script of terminal `t`, which the router started.
    pub(crate) fn terminal(&self, t: TerminalId) -> TerminalScript {
        self.scripts
            .terminal(t)
            .expect("the harness's spawner started that terminal")
    }

    /// The `Moment` `ms` milliseconds after a fixed start, on both clocks:
    /// every harness's first turn runs at `at(0)`.
    pub(crate) fn at(ms: u64) -> Moment {
        Moment {
            at: *BASE + Duration::from_millis(ms),
            unix: UnixSeconds(BASE_UNIX + ms / 1000),
            unix_ms: UnixMillis(BASE_UNIX * 1000 + ms),
        }
    }
}

/// Starts no close watchdog: a harness link has no connection to cut.
#[allow(clippy::unnecessary_wraps)] // the `SpawnThread` seam's signature
fn no_watchdog(_name: String, _f: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    Ok(())
}

mod context;
mod locked;
mod tests;

pub(crate) use context::{ContextCalls, recording_context, recording_service};
pub(crate) use locked::ends_while_locked;

/// A keeper that records what it is asked, drops the copies it is given and keeps the terminals; its first
/// [`take_orphans`](TerminalKeeper::take_orphans) hands over one orphan per id, whose descriptors are `/dev/null`
/// (a scripted terminal opens no PTY) and whose exit codes never come: it holds their senders.
struct OrphanKeeper {
    calls: KeeperCalls,
    /// What its take says of its list ([`TakenOrphans::whole`]).
    whole: bool,
    ids: parking_lot::Mutex<Vec<TerminalId>>,
    exits: parking_lot::Mutex<Vec<Sender<Option<i32>>>>,
}

impl OrphanKeeper {
    fn new(ids: &[u64], whole: bool) -> Self {
        Self {
            calls: KeeperCalls::default(),
            whole,
            ids: parking_lot::Mutex::new(ids.iter().copied().map(TerminalId::from).collect()),
            exits: parking_lot::Mutex::new(Vec::new()),
        }
    }
}

impl TerminalKeeper for OrphanKeeper {
    fn register(
        &self,
        id: TerminalId,
        _pid: u32,
        _fds: (std::os::fd::OwnedFd, std::os::fd::OwnedFd),
    ) {
        self.calls.0.lock().push(KeeperCall::Register(id));
    }

    fn close(&self, id: TerminalId) {
        self.calls.0.lock().push(KeeperCall::Close(id));
    }

    fn take_orphans(&self) -> TakenOrphans {
        let null = || -> std::os::fd::OwnedFd {
            std::fs::File::open("/dev/null").expect("/dev/null").into()
        };
        let ids = std::mem::take(&mut *self.ids.lock());
        let mut exits = self.exits.lock();
        let orphans = ids
            .into_iter()
            .map(|id| {
                let (tx, exit) = crossbeam_channel::unbounded();
                exits.push(tx);
                Orphan {
                    id,
                    pid: 4000 + u32::try_from(id.get()).expect("a small id"),
                    master: null(),
                    pidfd: null(),
                    exit,
                }
            })
            .collect();
        TakenOrphans {
            orphans,
            ended: Vec::new(),
            whole: self.whole,
        }
    }

    fn keeps(&self) -> bool {
        true
    }
}

/// Everything `f` logs on this thread, one line per event.
///
/// `tracing` decides once per log site whether anyone listens. While at most one subscriber is registered it asks the
/// current thread's only, so a site first reached by a test that captures nothing would be off for every later
/// capture. Two kept registered for good make it ask them all.
pub(crate) fn capture_logs(f: impl FnOnce()) -> String {
    #[derive(Clone, Default)]
    struct Buf(Arc<parking_lot::Mutex<Vec<u8>>>);
    impl io::Write for Buf {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.lock().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    static KEPT: std::sync::OnceLock<[tracing::Dispatch; 2]> = std::sync::OnceLock::new();
    KEPT.get_or_init(|| {
        let sink = || {
            tracing::Dispatch::new(
                tracing_subscriber::fmt()
                    .with_max_level(tracing::Level::DEBUG)
                    .with_writer(io::sink)
                    .finish(),
            )
        };
        [sink(), sink()]
    });
    let buf = Buf::default();
    let sink = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_ansi(false)
        .with_writer(move || sink.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, f);
    let bytes = buf.0.lock().clone();
    String::from_utf8(bytes).expect("utf8")
}

/// Orphan `id` of program `pid`, as the keeper hands one over after the take: stand-in descriptors (a scripted
/// terminal opens no PTY), and the sender of its exit code (kept unused by a test in which the program runs on).
pub(crate) fn late(id: TerminalId, pid: u32) -> (Orphan, Sender<Option<i32>>) {
    let null =
        || -> std::os::fd::OwnedFd { std::fs::File::open("/dev/null").expect("/dev/null").into() };
    let (tx, exit) = crossbeam_channel::unbounded();
    let orphan = Orphan {
        id,
        pid,
        master: null(),
        pidfd: null(),
        exit,
    };
    (orphan, tx)
}

/// Points `cfg` at a keeper that keeps the terminals and hands over, once, the orphans `ids` a crashed server left;
/// returns what it records.
pub(crate) fn orphan_keeper(cfg: &mut ServerConfig, ids: &[u64]) -> KeeperCalls {
    let keeper = OrphanKeeper::new(ids, true);
    let calls = keeper.calls.clone();
    cfg.keeper = Arc::new(keeper);
    calls
}

/// Like [`orphan_keeper`], the keeper's list not whole: more orphans may come after the take.
pub(crate) fn orphan_keeper_not_whole(cfg: &mut ServerConfig, ids: &[u64]) -> KeeperCalls {
    let keeper = OrphanKeeper::new(ids, false);
    let calls = keeper.calls.clone();
    cfg.keeper = Arc::new(keeper);
    calls
}

impl RouterHarness {
    /// The router, for a test that runs it as its thread does (`Router::run_guarded`). The scripts stay reachable
    /// through the [`TerminalScript`]s taken before ([`terminal`](Self::terminal)).
    pub(crate) fn into_router(self) -> Router {
        self.r
    }
}

impl RouterHarness {
    /// The arguments of the first `Relaunch` `w` was sent; `None` when it was sent no `Relaunch`.
    pub(crate) fn relaunch_args(&mut self, w: u64) -> Option<Vec<String>> {
        self.sent(w).into_iter().find_map(|m| match m {
            ServerMsg::Relaunch { args, .. } => {
                Some(args.iter().map(|a| a.as_str().to_owned()).collect())
            }
            _ => None,
        })
    }
}

/// An [`OrphanKeeper`] whose take of the orphans also reports terminals that ended during the restart (#439).
struct EndingKeeper {
    inner: OrphanKeeper,
    ended: parking_lot::Mutex<Vec<crate::EndedOrphan>>,
}

impl TerminalKeeper for EndingKeeper {
    fn register(
        &self,
        id: TerminalId,
        pid: u32,
        fds: (std::os::fd::OwnedFd, std::os::fd::OwnedFd),
    ) {
        self.inner.register(id, pid, fds);
    }

    fn close(&self, id: TerminalId) {
        self.inner.close(id);
    }

    fn take_orphans(&self) -> TakenOrphans {
        TakenOrphans {
            ended: std::mem::take(&mut *self.ended.lock()),
            ..self.inner.take_orphans()
        }
    }

    fn keeps(&self) -> bool {
        self.inner.keeps()
    }
}

/// Like [`orphan_keeper`], the take also reporting `ended`, each a terminal id and its exit code, as ended during
/// the restart; returns what it records.
pub(crate) fn orphan_keeper_ending(
    cfg: &mut ServerConfig,
    ids: &[u64],
    ended: &[(u64, Option<i32>)],
) -> KeeperCalls {
    let inner = OrphanKeeper::new(ids, true);
    let calls = inner.calls.clone();
    cfg.keeper = Arc::new(EndingKeeper {
        inner,
        ended: parking_lot::Mutex::new(
            ended
                .iter()
                .map(|&(id, code)| crate::EndedOrphan {
                    id: TerminalId::from(id),
                    code,
                })
                .collect(),
        ),
    });
    calls
}
