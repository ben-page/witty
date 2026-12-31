//! Shared harness: a real server on a temp runtime dir plus a protocol-level
//! test client. Every wait is deadline-based ([`LIVENESS`]) and only guards
//! against hangs; no test relies on it for timing.
#![allow(dead_code, clippy::expect_used, clippy::match_wild_err_arm)]

pub mod auto_workspace;
mod context;
mod helpers;
pub mod locking;
pub mod queries;

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use tempfile::TempDir;
use witty_core::{LayoutStore, SavedLayout, SessionRecord, SessionStore, StoreError};
use witty_persist::{JsonLayoutStore, JsonMailboxStore, JsonSessionStore};
use witty_platform::{
    Stream, connect_at, listen_at, runtime_dir_in, set_read_timeout, shutdown_stream,
    socket_path_in,
};
use witty_protocol::{
    ActivityEntryView, AttachTo, ClientEnv, ClientMsg, ClientPrefs, ConsentView, FrameReader,
    LaunchSpec, LayoutNode, LinkView, MAX_ARG, MAX_ARGS, MAX_ENV, MAX_INPUT, NotificationView,
    OverviewRequest, OverviewView, PROTO_VERSION, Pos, PosRange, SearchOutcome, ServerMsg,
    SessionView, TabView, TermUpdate, TerminalId, WindowModeView, WireText, WireToken, WireVec,
    WorkspaceSummary, WorkspaceView, write_client_msg, write_msg,
};
use witty_pty::PtySpawner;
use witty_pty::testing::ScriptedSpawner;
use witty_server::{
    ExitWaits, HelperExit, HelperLauncher, Intervals, LiveSettings, Served, ServerConfig,
    ServerError, Upgrade, run_with_shutdown, take_over,
};
use witty_term::ports::{
    AdoptSpec, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

#[allow(unused_imports)] // only some test binaries use the fake
pub use context::{Call, FakeContext, FakeGate, FakeLog, FakeMap};
#[allow(unused_imports)] // only some test binaries use the helpers
pub use helpers::{
    GIT_WAIT, PROGRAM, RecordingSpawner, cwd_of, git_reader, print_and_wait, run_and_sync,
    run_kitty_child, run_kitty_key, script, server_with_home, shell_server, spec_of, type_reaches,
    wait_marks_routed, written,
};

/// A launcher that hands each launch's exit reporter to the test, or
/// refuses to launch while `fail` is set.
pub struct FakeLauncher {
    pub launches: Sender<HelperExit>,
    /// The session bus address each launch was given, sent before its `launches` entry.
    pub buses: Sender<Option<String>>,
    /// The token each launch was given, sent before its `launches` entry: the server's own helper attaches with it.
    pub tokens: Sender<WireToken>,
    pub fail: Arc<AtomicBool>,
}

impl HelperLauncher for FakeLauncher {
    fn launch(
        &self,
        exit: HelperExit,
        session_bus: Option<&str>,
        token: &WireToken,
    ) -> io::Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let _ = self.buses.send(session_bus.map(str::to_owned));
        let _ = self.tokens.send(token.clone());
        let _ = self.launches.send(exit);
        Ok(())
    }
}

/// Upper bound for any wait. Generous so loaded machines don't flake.
pub const LIVENESS: Duration = Duration::from_secs(20);

/// Polls `cond` until it holds, failing with `what` after [`LIVENESS`]. The
/// sleep is only a polling interval, never a synchronisation point.
pub fn poll_until(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIVENESS;
    while !cond() {
        assert!(Instant::now() < deadline, "{what}: not within {LIVENESS:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Whether [`process_running`] can tell; tests that depend on it skip their
/// check where it cannot (only Linux reads `/proc` so far).
pub const CAN_CHECK_PROCESSES: bool = cfg!(target_os = "linux");

/// Whether process `pid` is running (a zombie is not).
#[cfg(target_os = "linux")]
pub fn process_running(pid: u32) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    // The state follows the parenthesised command name.
    stat.rsplit_once(')')
        .is_some_and(|(_, rest)| !rest.trim_start().starts_with('Z'))
}

/// Not implemented here: check [`CAN_CHECK_PROCESSES`] first.
#[cfg(not(target_os = "linux"))]
pub fn process_running(_pid: u32) -> bool {
    false
}

/// The configuration of a server on real shells: `/bin/sh` on real PTYs, its stores in `state`.
fn real_config(state: &Path) -> ServerConfig {
    let mut cfg = ServerConfig::new(
        Box::new(JsonSessionStore::new(state)),
        Arc::new(PtySpawner),
        LiveSettings::new(vec!["/bin/sh".into()]),
    );
    cfg.settings.emulator.scrollback = 1000;
    cfg.intervals = Intervals::for_tests();
    cfg.layouts = Box::new(JsonLayoutStore::new(state));
    cfg.mailbox = Box::new(JsonMailboxStore::new(state));
    cfg
}

/// A server running `run` on its own thread.
pub struct TestServer {
    /// The runtime dir, when the server owns it (not one taking over, whose test holds it).
    _runtime: Option<TempDir>,
    state_tmp: Option<TempDir>,
    /// The state dir (Recently closed lives here).
    pub state: PathBuf,
    /// The socket path.
    pub sock: PathBuf,
    /// Ends the server and its terminals; `Drop` signals it, which no queue
    /// budget can lose (a window's `QuitAll` can be). `None` for a server
    /// whose caller holds the only sender (`start_with_shutdown`), so that
    /// dropping it really disconnects the channel.
    shutdown: Option<Sender<()>>,
    done: Receiver<Result<Served, ServerError>>,
    exited: bool,
}

impl TestServer {
    /// A server with fresh runtime and state dirs.
    pub fn start() -> Self {
        let state = tempfile::tempdir().expect("state dir");
        let mut s = Self::start_with_state(state.path());
        s.state_tmp = Some(state);
        s
    }

    /// A server with a fresh runtime dir and the given state dir.
    pub fn start_with_state(state: &Path) -> Self {
        Self::start_inner(
            state,
            real_config(state),
            |_, _| {},
            ExitWaits::for_tests(),
            None,
        )
    }

    /// A server with fresh dirs that ends everything, as on `SIGTERM`, when
    /// the returned sender sends.
    pub fn start_with_shutdown() -> (Self, Sender<()>) {
        Self::start_with_shutdown_and(|_| {}, ExitWaits::for_tests())
    }

    /// Like [`start_with_shutdown`](Self::start_with_shutdown), with a
    /// configuration changed by `tweak` and the exit path's waits given.
    pub fn start_with_shutdown_and(
        tweak: impl FnOnce(&mut ServerConfig),
        waits: ExitWaits,
    ) -> (Self, Sender<()>) {
        let state = tempfile::tempdir().expect("state dir");
        let (tx, rx) = bounded(1);
        let mut s = Self::start_inner(
            state.path(),
            real_config(state.path()),
            |cfg, _| tweak(cfg),
            waits,
            Some(rx),
        );
        s.state_tmp = Some(state);
        (s, tx)
    }

    /// A server with fresh dirs and a configuration changed by `tweak`
    /// (the default runs `/bin/sh` with real PTYs).
    pub fn start_with_config(tweak: impl FnOnce(&mut ServerConfig)) -> Self {
        Self::start_with_waits(tweak, ExitWaits::for_tests())
    }

    /// Like [`start_with_config`](Self::start_with_config), with the exit
    /// path's waits given (a long store wait holds a server in its exit
    /// while a [`GatedStore`] is closed).
    pub fn start_with_waits(tweak: impl FnOnce(&mut ServerConfig), waits: ExitWaits) -> Self {
        let state = tempfile::tempdir().expect("state dir");
        let mut s = Self::start_inner(
            state.path(),
            real_config(state.path()),
            |cfg, _| tweak(cfg),
            waits,
            None,
        );
        s.state_tmp = Some(state);
        s
    }

    /// A server whose settings follow the returned sender; the
    /// configuration is changed by `tweak` first. The channel is a rendezvous: `send` returns once the
    /// router has taken the value, so what a test sends afterwards is handled under it.
    pub fn start_live(tweak: impl FnOnce(&mut ServerConfig)) -> (Self, Sender<LiveSettings>) {
        let state = tempfile::tempdir().expect("state dir");
        let (tx, rx) = bounded(0);
        let mut s = Self::start_inner(
            state.path(),
            real_config(state.path()),
            |cfg, _| {
                tweak(cfg);
                cfg.live = rx;
            },
            ExitWaits::for_tests(),
            None,
        );
        s.state_tmp = Some(state);
        (s, tx)
    }

    /// A server on scripted terminals ([`ServerConfig::for_tests`]: nothing stored, no real process), and the
    /// spawner a test drives them through.
    pub fn scripted() -> (Self, Arc<ScriptedSpawner>) {
        Self::scripted_with(|_| {})
    }

    /// Like [`scripted`](Self::scripted), with the configuration changed by `tweak` (its `exit_waits`
    /// included).
    pub fn scripted_with(tweak: impl FnOnce(&mut ServerConfig)) -> (Self, Arc<ScriptedSpawner>) {
        let state = tempfile::tempdir().expect("state dir");
        let (mut s, spawner) = Self::scripted_inner(state.path(), false, |cfg, _| tweak(cfg), None);
        s.state_tmp = Some(state);
        (s, spawner)
    }

    /// Like [`scripted_with`](Self::scripted_with), its stores the JSON ones in `state`, as a real server's
    /// are: what it saves (Recently closed, the layouts, the messages) is there for a server started on `state` later.
    pub fn scripted_in(
        state: &Path,
        tweak: impl FnOnce(&mut ServerConfig),
    ) -> (Self, Arc<ScriptedSpawner>) {
        Self::scripted_inner(state, true, |cfg, _| tweak(cfg), None)
    }

    /// Like [`scripted_in`](Self::scripted_in), `tweak` also given the server's runtime folder, where its socket is,
    /// so a test puts there what a real server holds beside it (the hook socket, the server lock).
    pub fn scripted_in_runtime(
        state: &Path,
        tweak: impl FnOnce(&mut ServerConfig, &Path),
    ) -> (Self, Arc<ScriptedSpawner>) {
        Self::scripted_inner(state, true, tweak, None)
    }

    /// Like [`scripted_in`](Self::scripted_in), ending everything, as on `SIGTERM`, when the returned sender
    /// sends.
    pub fn scripted_in_with_shutdown(state: &Path) -> (Self, Arc<ScriptedSpawner>, Sender<()>) {
        let (tx, rx) = bounded(1);
        let (s, spawner) = Self::scripted_inner(state, true, |_, _| {}, Some(rx));
        (s, spawner, tx)
    }

    fn scripted_inner(
        state: &Path,
        stored: bool,
        tweak: impl FnOnce(&mut ServerConfig, &Path),
        caller_shutdown: Option<Receiver<()>>,
    ) -> (Self, Arc<ScriptedSpawner>) {
        let spawner = ScriptedSpawner::new();
        let mut cfg = ServerConfig::for_tests();
        cfg.spawner = spawner.clone();
        if stored {
            cfg.store = Box::new(JsonSessionStore::new(state));
            cfg.layouts = Box::new(JsonLayoutStore::new(state));
            cfg.mailbox = Box::new(JsonMailboxStore::new(state));
        }
        // `start_inner` sets the waits before `tweak`, which may change them.
        let waits = cfg.exit_waits;
        let s = Self::start_inner(state, cfg, tweak, waits, caller_shutdown);
        (s, spawner)
    }

    /// Like [`start_live`](Self::start_live), on scripted terminals ([`scripted_with`](Self::scripted_with)).
    pub fn scripted_live(
        tweak: impl FnOnce(&mut ServerConfig),
    ) -> (Self, Arc<ScriptedSpawner>, Sender<LiveSettings>) {
        let (tx, rx) = bounded(0);
        let (server, spawner) = Self::scripted_with(|cfg| {
            tweak(cfg);
            cfg.live = rx;
        });
        (server, spawner, tx)
    }

    fn start_inner(
        state: &Path,
        mut cfg: ServerConfig,
        tweak: impl FnOnce(&mut ServerConfig, &Path),
        waits: ExitWaits,
        caller_shutdown: Option<Receiver<()>>,
    ) -> Self {
        let (shutdown_tx, shutdown) = if let Some(rx) = caller_shutdown {
            (None, rx)
        } else {
            let (tx, rx) = bounded(1);
            (Some(tx), rx)
        };
        let runtime = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()
            .expect("runtime dir");
        let dir = runtime_dir_in(runtime.path()).expect("runtime_dir_in");
        let sock = socket_path_in(&dir);
        let listener = listen_at(&sock).expect("listen_at");
        cfg.exit_waits = waits;
        tweak(&mut cfg, &dir);
        let (tx, done) = unbounded();
        thread::Builder::new()
            .name("test-server".into())
            .spawn(move || {
                let _ = tx.send(run_with_shutdown(listener, cfg, shutdown));
            })
            .expect("spawn server thread");
        Self {
            _runtime: Some(runtime),
            state_tmp: None,
            state: state.to_path_buf(),
            sock,
            shutdown: shutdown_tx,
            done,
            exited: false,
        }
    }

    /// A server that takes over from an older one (`take_over`) with `cfg` and `upgrade`: it listens at `sock`, on
    /// the listener the older server hands it or one it binds there itself, once the older server has released it.
    /// The test holds the runtime dir. Dropped, it is asked to stop, as on `SIGTERM`.
    pub fn taking_over(sock: &Path, state: &Path, cfg: ServerConfig, upgrade: Upgrade) -> Self {
        let (shutdown_tx, shutdown) = bounded(1);
        let (tx, done) = unbounded();
        thread::Builder::new()
            .name("test-new-server".into())
            .spawn(move || {
                let _ = tx.send(take_over(cfg, upgrade, shutdown));
            })
            .expect("spawn server thread");
        Self {
            _runtime: None,
            state_tmp: None,
            state: state.to_path_buf(),
            sock: sock.to_path_buf(),
            shutdown: Some(shutdown_tx),
            done,
            exited: false,
        }
    }

    /// Connects, completes the handshake and sends `Pace`.
    pub fn connect(&self) -> TestClient {
        TestClient::connect(&self.sock, ClientOptions::default())
    }

    /// Like [`connect`](Self::connect) with options.
    pub fn connect_with(&self, opts: ClientOptions) -> TestClient {
        TestClient::connect(&self.sock, opts)
    }

    /// A connected socket with no handshake.
    pub fn raw_stream(&self) -> Stream {
        connect_at(&self.sock).expect("connect_at")
    }

    /// Asks the server to end everything, as `SIGTERM` does. Nothing for a server whose caller holds the shutdown
    /// sender.
    pub fn stop(&self) {
        if let Some(shutdown) = &self.shutdown {
            let _ = shutdown.try_send(());
        }
    }

    /// Waits for `run` to return and asserts it stopped as usual.
    pub fn wait_exit(&mut self) {
        let served = self.wait_result().expect("server returned an error");
        assert_eq!(served, Served::Stopped);
    }

    /// Whether `run` is still running: has not returned. Never blocks.
    pub fn running(&self) -> bool {
        !self.exited && self.done.is_empty()
    }

    /// Waits for `run` to return and returns what it returned.
    pub fn wait_result(&mut self) -> Result<Served, ServerError> {
        match self.done.recv_timeout(LIVENESS) {
            Ok(r) => {
                self.exited = true;
                r
            }
            Err(_) => panic!("server did not exit within {LIVENESS:?}"),
        }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if self.exited {
            return;
        }
        // End every terminal so no shell outlives the test, and wait for the
        // server to return: a test that holds the server in its exit (a closed
        // gate) must release it before the server drops.
        if let Some(shutdown) = &self.shutdown {
            // Not a window's `QuitAll`: under a tiny queue budget the server
            // drops that window for overflow before it handles the quit, and
            // the drop would wait out `LIVENESS`.
            let _ = shutdown.try_send(());
        } else if let Ok(s) = connect_at(&self.sock) {
            // The caller holds the shutdown sender: end it as a window would.
            let _ = write_msg(&mut &s, &hello());
            let attach = ClientMsg::Attach {
                to: AttachTo::Default,
                launch: None,
                env: Box::default(),
            };
            let _ = write_msg(&mut &s, &attach);
            let _ = write_msg(&mut &s, &ClientMsg::QuitAll);
        }
        // A server already in its exit has no listener to connect to; one
        // that returned makes this return at once.
        let _ = self.done.recv_timeout(LIVENESS);
    }
}

/// How a [`TestClient`] behaves.
#[derive(Clone, Debug)]
pub struct ClientOptions {
    /// Acknowledge every `TermUpdate` with `FrameDone` as it arrives.
    pub auto_ack: bool,
    /// `draw_ms` reported in each `FrameDone`.
    pub draw_ms: f32,
    /// Read the socket at all (false: read up to the first `Workspace`, then never again).
    pub read: bool,
    /// The workspace to attach to.
    pub attach: AttachTo,
    /// What the first tab runs when the attach creates a workspace.
    pub launch: Option<LaunchSpec>,
    /// The session variables the client sends.
    pub env: ClientEnv,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            auto_ack: true,
            draw_ms: 1.0,
            read: true,
            attach: AttachTo::Default,
            launch: None,
            env: ClientEnv::default(),
        }
    }
}

/// One message from the server and when the client decoded it.
#[derive(Debug, Clone)]
pub struct Received {
    /// Decode time.
    pub at: Instant,
    /// The message.
    pub msg: ServerMsg,
}

struct ArcStream(Arc<Stream>);

impl Read for ArcStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

#[derive(Default)]
struct Screen {
    cols: u16,
    rows: Vec<String>,
}

/// A protocol-level client that mirrors the screen as text.
pub struct TestClient {
    stream: Arc<Stream>,
    write_lock: Arc<Mutex<()>>,
    rx: Receiver<Received>,
    acking: Arc<AtomicBool>,
    /// The latest workspace view.
    pub workspace: Option<WorkspaceView>,
    /// The latest Recently closed list.
    pub closed: Option<Vec<SessionView>>,
    /// Notices received.
    pub notices: Vec<String>,
    /// `Placed` messages, in order.
    pub placed: Vec<ServerMsg>,
    /// The latest selected text.
    pub selected: Option<String>,
    /// `Span` answers as `(request, range)`, in order.
    pub spans: Vec<(u32, Option<PosRange>)>,
    /// `SearchResult` answers as `(request, outcome)`, in order.
    pub searches: Vec<(u32, SearchOutcome)>,
    /// `SearchMatches` answers as `(request, matches)`, in order.
    pub visible_matches: Vec<(u32, Vec<PosRange>)>,
    /// `Link` answers as `(request, link)`, in order.
    pub quick_matches: Vec<(u32, Vec<witty_protocol::QuickMatchView>)>,
    pub links: Vec<(u32, Option<LinkView>)>,
    /// The latest `ForegroundBusy` per terminal.
    pub busy: HashMap<u64, bool>,
    screens: HashMap<u64, Screen>,
    /// The row starts each terminal's updates last carried (an update without them keeps the last set).
    pub row_starts: HashMap<u64, Vec<Pos>>,
    /// The first position each terminal's screen still holds, as of its latest update.
    pub oldest: HashMap<u64, Pos>,
    /// The server closed the connection.
    pub eof: bool,
    /// `WindowClosed` arrived (the window was closed on purpose).
    pub window_closed: bool,
    /// Workspaces from `OpenWindow`, in order.
    pub opened: Vec<u64>,
    /// Tabs from `TabDropOffered`, in order.
    pub offers: Vec<u64>,
    /// How many `TermUpdate`s arrived per terminal.
    pub updates: HashMap<u64, usize>,
    /// The latest list of every workspace.
    pub workspaces: Option<Vec<WorkspaceSummary>>,
    /// `RepoOffer`s as `(terminal, repo, repo_name)`, in order.
    pub repo_offers: Vec<(u64, String, String)>,
    /// `TerminalNotification`s, in order.
    pub notifications: Vec<NotificationView>,
    /// `Activity` messages as `(terminal, reset, entries)`, in order.
    pub activity: Vec<(u64, bool, Vec<ActivityEntryView>)>,
    /// `ActivityOutput` answers as `(terminal, entry, text, truncated)`, in order.
    pub activity_outputs: Vec<(u64, u64, String, bool)>,
    /// `ConsentRequest`s, in order.
    pub consents: Vec<ConsentView>,
    /// The latest Overview.
    pub overview: Option<OverviewView>,
    /// How many Overviews arrived.
    pub overviews: usize,
    /// The last needs-you count received.
    pub needs_you: Option<u32>,
    /// Activation tokens of `Raise`s, in order.
    pub raises: Vec<Option<String>>,
    /// Requests of `OverviewRequest`s, in order.
    pub overview_requests: Vec<OverviewRequest>,
    /// Requests of `OpenOverview`s, in order.
    pub open_overviews: Vec<OverviewRequest>,
    /// `HandedOff` arrived (a handoff attach was carried out in another window).
    pub handed_off: bool,
    /// The ids of every `Synced` that arrived, in order.
    pub synced: Vec<u64>,
    /// The id the next [`sync`](Self::sync) sends.
    next_sync: u64,
}

fn send_on(stream: &Stream, lock: &Mutex<()>, msg: &ClientMsg) -> io::Result<()> {
    let _guard = lock.lock().expect("write lock");
    write_client_msg(&mut &*stream, msg)
}

impl TestClient {
    fn connect(sock: &Path, opts: ClientOptions) -> Self {
        let stream = Arc::new(connect_at(sock).expect("connect_at"));
        let write_lock = Arc::new(Mutex::new(()));
        let hello = ClientMsg::Hello {
            proto: PROTO_VERSION,
            client_version: "test".into(),
        };
        send_on(&stream, &write_lock, &hello).expect("send Hello");
        let attach = ClientMsg::Attach {
            to: opts.attach,
            launch: opts.launch,
            env: Box::new(opts.env),
        };
        send_on(&stream, &write_lock, &attach).expect("send Attach");
        set_read_timeout(&stream, Some(LIVENESS)).expect("timeout");
        let mut reader = FrameReader::new(ArcStream(Arc::clone(&stream)));
        match reader.read_msg::<ServerMsg>().expect("read Welcome") {
            Some(ServerMsg::Welcome { proto, .. }) => assert_eq!(proto, PROTO_VERSION),
            other => panic!("expected Welcome, got {other:?}"),
        }
        let acking = Arc::new(AtomicBool::new(opts.auto_ack));
        let (tx, rx) = unbounded();
        let mut client = Self {
            stream: Arc::clone(&stream),
            write_lock: Arc::clone(&write_lock),
            rx,
            acking: Arc::clone(&acking),
            workspace: None,
            closed: None,
            notices: Vec::new(),
            placed: Vec::new(),
            selected: None,
            spans: Vec::new(),
            searches: Vec::new(),
            visible_matches: Vec::new(),
            links: Vec::new(),
            quick_matches: Vec::new(),
            busy: HashMap::new(),
            screens: HashMap::new(),
            row_starts: HashMap::new(),
            oldest: HashMap::new(),
            eof: false,
            window_closed: false,
            opened: Vec::new(),
            offers: Vec::new(),
            updates: HashMap::new(),
            workspaces: None,
            repo_offers: Vec::new(),
            notifications: Vec::new(),
            activity: Vec::new(),
            activity_outputs: Vec::new(),
            consents: Vec::new(),
            overview: None,
            overviews: 0,
            needs_you: None,
            raises: Vec::new(),
            overview_requests: Vec::new(),
            open_overviews: Vec::new(),
            handed_off: false,
            synced: Vec::new(),
            next_sync: 1,
        };
        // A refused attach may already have ended the connection: the
        // write can fail with a closed socket, and the reader still sees
        // `WindowClosed`, then EOF. Any other failure is a harness fault.
        match send_on(&stream, &write_lock, &ClientMsg::Pace { refresh_hz: 60.0 }) {
            Ok(()) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                ) => {}
            Err(e) => panic!("the Pace write failed with {:?}: {e}", e.kind()),
        }
        if !opts.read {
            // Read up to the first workspace view (the first Overview for a
            // connection without a workspace), then stop reading forever.
            while client.workspace.is_none() && client.overview.is_none() {
                let msg = reader
                    .read_msg::<ServerMsg>()
                    .expect("read")
                    .expect("eof before workspace");
                client.apply(&msg);
            }
            drop(tx);
            return client;
        }
        set_read_timeout(&stream, None).expect("clear timeout");
        let draw_ms = opts.draw_ms;
        thread::Builder::new()
            .name("test-client-read".into())
            .spawn(move || read_loop(reader, &tx, &stream, &write_lock, &acking, draw_ms))
            .expect("spawn reader");
        client
    }

    /// Drops the connection without a `Detach`, as a crashed process does.
    pub fn disconnect(&self) {
        let _ = shutdown_stream(&self.stream);
    }

    /// Sends `msg`, panicking on failure.
    pub fn send(&self, msg: &ClientMsg) {
        send_on(&self.stream, &self.write_lock, msg).expect("send");
    }

    /// Sends `msg`; an error once the server has closed the connection.
    pub fn try_send(&self, msg: &ClientMsg) -> io::Result<()> {
        send_on(&self.stream, &self.write_lock, msg)
    }

    /// Writes `bytes` as they are, under the write lock: a hand-built frame, for a value no `ClientMsg` can hold.
    pub fn send_raw(&self, bytes: &[u8]) -> io::Result<()> {
        let _guard = self.write_lock.lock().expect("write lock");
        (&*self.stream).write_all(bytes)
    }

    /// Types `s` into terminal `t`.
    pub fn type_str(&self, t: u64, s: &str) {
        self.send(&ClientMsg::Text {
            term: TerminalId::from(t),
            text: typed(s),
        });
    }

    /// Turns automatic `FrameDone` on or off.
    pub fn set_acking(&self, on: bool) {
        self.acking.store(on, Ordering::SeqCst);
    }

    fn apply(&mut self, msg: &ServerMsg) {
        match msg {
            ServerMsg::Workspace(w) => self.workspace = Some(w.clone()),
            ServerMsg::ClosedSessions(s) => self.closed = Some(s.to_vec()),
            ServerMsg::Notice { text } => self.notices.push(text.to_string()),
            ServerMsg::Placed { .. } => self.placed.push(msg.clone()),
            ServerMsg::SelectedText { text } => self.selected = Some(text.to_string()),
            ServerMsg::Span { request, range, .. } => self.spans.push((*request, *range)),
            ServerMsg::SearchResult {
                request, outcome, ..
            } => self.searches.push((*request, outcome.clone())),
            ServerMsg::SearchMatches {
                request, matches, ..
            } => self.visible_matches.push((*request, matches.to_vec())),
            ServerMsg::Link { request, link, .. } => self.links.push((*request, link.clone())),
            ServerMsg::QuickMatches {
                request, matches, ..
            } => self
                .quick_matches
                .push((*request, matches.as_slice().to_vec())),
            ServerMsg::WindowClosed => self.window_closed = true,
            ServerMsg::OpenWindow { workspace } => self.opened.push(workspace.0),
            ServerMsg::TabDropOffered { tab } => self.offers.push(tab.0),
            ServerMsg::Workspaces(list) => self.workspaces = Some(list.to_vec()),
            ServerMsg::RepoOffer {
                term,
                repo,
                repo_name,
            } => self
                .repo_offers
                .push((term.0, repo.to_string(), repo_name.to_string())),
            ServerMsg::TerminalNotification(n) => self.notifications.push(n.clone()),
            ServerMsg::Activity {
                term,
                reset,
                entries,
            } => self.activity.push((term.0, *reset, entries.to_vec())),
            ServerMsg::ActivityOutput {
                term,
                entry,
                text,
                truncated,
            } => self
                .activity_outputs
                .push((term.0, *entry, text.to_string(), *truncated)),
            ServerMsg::ConsentRequest(c) => self.consents.push(c.clone()),
            ServerMsg::Overview(v) => {
                self.overview = Some(v.clone());
                self.overviews += 1;
            }
            ServerMsg::Raise { activation_token } => {
                self.raises
                    .push(activation_token.as_deref().map(str::to_owned));
            }
            ServerMsg::OverviewRequest(r) => self.overview_requests.push(*r),
            ServerMsg::OpenOverview { request } => self.open_overviews.push(*request),
            ServerMsg::NeedsYou { count } => self.needs_you = Some(*count),
            ServerMsg::HandedOff => self.handed_off = true,
            ServerMsg::Synced { id } => self.synced.push(*id),
            ServerMsg::ForegroundBusy { term, busy } => {
                self.busy.insert(term.0, *busy);
            }
            ServerMsg::TermUpdate(u) => {
                *self.updates.entry(u.term.0).or_default() += 1;
                if let Some(starts) = &u.row_starts {
                    self.row_starts.insert(u.term.0, starts.clone());
                }
                self.oldest.insert(u.term.0, u.oldest);
                let s = self.screens.entry(u.term.0).or_default();
                s.cols = u.cols;
                if u.full || s.rows.len() != usize::from(u.rows) {
                    s.rows = vec![String::new(); usize::from(u.rows)];
                }
                for row in &u.changed {
                    let text: String = row.runs.iter().map(|r| r.text.as_str()).collect();
                    if let Some(slot) = s.rows.get_mut(usize::from(row.index)) {
                        *slot = text;
                    }
                }
            }
            _ => {}
        }
    }

    /// Waits until the router has handled every message this client sent before, and the session has written
    /// everything those caused (and answered every query handed over before): sends `Sync` with a fresh id and
    /// reads to its `Synced`, past any older one. Fails after [`LIVENESS`], or at once at the end of the stream.
    ///
    /// It says nothing about PTY output: the router handles a terminal's events from the same inbox, so scripted
    /// output that returned before the `Sync` was sent is covered, a real shell's is not.
    pub fn sync(&mut self) {
        let id = self.next_sync;
        self.next_sync += 1;
        // A write that fails is a closed connection; the wait below reads to its end and says so.
        let _ = self.try_send(&ClientMsg::Sync { id });
        self.wait_for(
            "Synced",
            |_, m| matches!(m, ServerMsg::Synced { id: got } if *got == id),
        );
    }

    /// The next message within `timeout`, applied to the mirrored state.
    /// `None` on timeout or end of stream (then `eof` is set).
    pub fn next(&mut self, timeout: Duration) -> Option<Received> {
        match self.rx.recv_timeout(timeout) {
            Ok(r) => {
                self.apply(&r.msg);
                Some(r)
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                self.eof = true;
                None
            }
        }
    }

    /// Reads until a message satisfies `pred` (checked after applying it).
    pub fn wait_for(
        &mut self,
        what: &str,
        pred: impl FnMut(&Self, &ServerMsg) -> bool,
    ) -> Received {
        self.wait_for_within(what, LIVENESS, pred)
    }

    /// [`TestClient::wait_for`] with its own bound, for an answer whose time limit is longer than [`LIVENESS`].
    pub fn wait_for_within(
        &mut self,
        what: &str,
        limit: Duration,
        mut pred: impl FnMut(&Self, &ServerMsg) -> bool,
    ) -> Received {
        let deadline = Instant::now() + limit;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "timed out waiting for {what}");
            match self.next(left) {
                Some(r) if pred(self, &r.msg) => return r,
                Some(_) => {}
                None => assert!(!self.eof, "connection closed while waiting for {what}"),
            }
        }
    }

    /// Reads until `cond` holds for the mirrored state (checked first).
    pub fn wait_until(&mut self, what: &str, mut cond: impl FnMut(&Self) -> bool) {
        if cond(self) {
            return;
        }
        self.wait_for(what, |c, _| cond(c));
    }

    /// Waits for a workspace view satisfying `cond` and returns it.
    pub fn wait_workspace(&mut self, cond: impl Fn(&WorkspaceView) -> bool) -> WorkspaceView {
        self.wait_until("workspace view", |c| {
            c.workspace.as_ref().is_some_and(&cond)
        });
        self.workspace.clone().expect("workspace")
    }

    /// Waits for an Overview satisfying `cond` and returns it.
    pub fn wait_overview(&mut self, cond: impl Fn(&OverviewView) -> bool) -> OverviewView {
        self.wait_until("overview", |c| c.overview.as_ref().is_some_and(&cond));
        self.overview.clone().expect("overview")
    }

    /// Waits until terminal `t`'s screen contains `needle`.
    pub fn wait_screen(&mut self, t: u64, needle: &str) {
        let what = format!("{needle:?} on terminal {t}");
        self.wait_until(&what, |c| c.screen_text(t).contains(needle));
    }

    /// Waits for an update of terminal `t` satisfying `cond`.
    pub fn wait_update(
        &mut self,
        t: u64,
        cond: impl Fn(&TermUpdate) -> bool,
    ) -> (Instant, TermUpdate) {
        let r = self.wait_for(
            "term update",
            |_, m| matches!(m, ServerMsg::TermUpdate(u) if u.term.0 == t && cond(u)),
        );
        match r.msg {
            ServerMsg::TermUpdate(u) => (r.at, u),
            _ => unreachable!("predicate matched a TermUpdate"),
        }
    }

    /// Waits until the server closes the connection.
    pub fn wait_eof(&mut self) {
        let deadline = Instant::now() + LIVENESS;
        while !self.eof {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "connection was not closed");
            self.next(left);
        }
    }

    /// Terminal `t`'s mirrored screen, rows joined by newlines.
    pub fn screen_text(&self, t: u64) -> String {
        self.screens.get(&t).map_or_default(|s| s.rows.join("\n"))
    }

    /// Terminal `t`'s rows.
    pub fn screen_rows(&self, t: u64) -> Vec<String> {
        self.screens.get(&t).map_or_default(|s| s.rows.clone())
    }

    /// Terminal `t`'s size as `(cols, rows)` from its last update.
    pub fn size_of(&self, t: u64) -> Option<(u16, u16)> {
        self.screens
            .get(&t)
            .and_then(|s| u16::try_from(s.rows.len()).ok().map(|r| (s.cols, r)))
    }
}

fn read_loop(
    mut reader: FrameReader<ArcStream>,
    tx: &Sender<Received>,
    stream: &Stream,
    lock: &Mutex<()>,
    acking: &AtomicBool,
    draw_ms: f32,
) {
    while let Ok(Some(msg)) = reader.read_msg::<ServerMsg>() {
        let at = Instant::now();
        if let ServerMsg::TermUpdate(u) = &msg
            && acking.load(Ordering::SeqCst)
        {
            let _ = send_on(
                stream,
                lock,
                &ClientMsg::FrameDone {
                    seq: u.seq,
                    draw_ms,
                },
            );
        }
        if tx.send(Received { at, msg }).is_err() {
            return;
        }
    }
}

/// Terminal ids of a tab, in layout order.
pub fn leaves(tab: &TabView) -> Vec<u64> {
    tab.nodes()
        .iter()
        .filter_map(|n| match n {
            LayoutNode::Leaf(t) => Some(t.0),
            LayoutNode::Split { .. } => None,
        })
        .collect()
}

/// Terminal ids of the active tab.
pub fn active_terms(ws: &WorkspaceView) -> Vec<u64> {
    ws.tabs.get(ws.active_tab as usize).map_or_default(leaves)
}

/// Connects and attaches, returning the client and its first terminal.
pub fn attach(server: &TestServer) -> (TestClient, u64) {
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let t = active_terms(&ws)[0];
    (c, t)
}

/// Waits until the router has handled everything `c` sent, and `c` has read every message the router queued
/// for it before: a [`TestClient::sync`]. The session writes a `Synced` after the answers of every query handed
/// over before it, so the span query this once sent is not needed.
pub fn flush(c: &mut TestClient) {
    c.sync();
}

/// Subscribes `c` to the Overview and waits until the router handled it and `c` has read the fresh view.
pub fn subscribe_and_sync(c: &mut TestClient) {
    c.send(&ClientMsg::SubscribeOverview { on: true });
    c.sync();
}

/// Tells the server window `c`'s window mode (its prefs, auto workspace per
/// repo off).
pub fn set_mode(c: &TestClient, mode: WindowModeView) {
    c.send(&ClientMsg::SetPrefs(ClientPrefs {
        window_mode: mode,
        auto_workspace_per_repo: false,
    }));
}

/// Focus the second window last, then switch both to Single window mode.
/// The second window keeps both workspaces and the first receives `WindowClosed`.
pub fn combine_windows(a: &mut TestClient, b: &mut TestClient) {
    let first = a.workspace.as_ref().expect("first workspace").id;
    let second = b.workspace.as_ref().expect("second workspace").id;
    a.send(&ClientMsg::WindowFocused { focused: true });
    a.send(&ClientMsg::WindowFocused { focused: false });
    flush(a);
    b.send(&ClientMsg::WindowFocused { focused: true });
    flush(b);
    set_mode(a, WindowModeView::Single);
    flush(a);
    set_mode(b, WindowModeView::Single);
    a.wait_eof();
    assert!(a.window_closed);
    b.wait_until("both workspaces in the surviving window", |c| {
        let Some(list) = &c.workspaces else {
            return false;
        };
        let Some(owner) = list
            .iter()
            .find(|ws| ws.id == second && ws.shown)
            .and_then(|ws| ws.owner)
        else {
            return false;
        };
        list.iter()
            .any(|ws| ws.id == first && !ws.shown && ws.owner == Some(owner))
    });
}

/// Connects with `to` (an empty window or the tray, say) and the default
/// options otherwise.
pub fn attach_with(server: &TestServer, to: AttachTo) -> TestClient {
    server.connect_with(ClientOptions {
        attach: to,
        ..ClientOptions::default()
    })
}

/// A launch's program and arguments, each within its cap.
pub fn args(xs: &[&str]) -> WireVec<WireText<MAX_ARG>, MAX_ARGS> {
    WireVec::try_new(
        xs.iter()
            .map(|x| WireText::try_new(*x).expect("within the cap"))
            .collect(),
    )
    .expect("within the cap")
}

/// A launch's environment pairs, each within its cap.
pub fn env_pairs(xs: &[(&str, &str)]) -> WireVec<(WireText<MAX_ARG>, WireText<MAX_ARG>), MAX_ENV> {
    WireVec::try_new(
        xs.iter()
            .map(|(k, v)| {
                (
                    WireText::try_new(*k).expect("within the cap"),
                    WireText::try_new(*v).expect("within the cap"),
                )
            })
            .collect(),
    )
    .expect("within the cap")
}

/// Text for `Text`, within its cap.
pub fn typed(s: &str) -> WireText<MAX_INPUT> {
    WireText::try_new(s.to_owned()).expect("within the input cap")
}

/// The position of column `col` of viewport row `row`, as of the latest update.
pub fn pos(c: &TestClient, t: u64, row: usize, col: u32) -> Pos {
    let start = &c.row_starts[&t][row];
    Pos::new(start.screen, start.line, start.offset + col)
}

/// Asks for the text of `range` and waits for the answer.
pub fn select_range(c: &mut TestClient, t: u64, range: PosRange) -> String {
    c.selected = None;
    c.send(&ClientMsg::SelectRange {
        term: TerminalId::from(t),
        range,
        block: false,
    });
    c.wait_until("selected text", |c| c.selected.is_some());
    c.selected.clone().expect("selected")
}

/// The `Hello` a test client sends.
pub fn hello() -> ClientMsg {
    ClientMsg::Hello {
        proto: PROTO_VERSION,
        client_version: "test".into(),
    }
}

/// Sends `Hello` on a raw connection.
pub fn send_hello(s: &Stream) {
    write_msg(&mut &*s, &hello()).expect("send Hello");
}

/// Whether a new connection to `sock` is welcomed: it connects, sends
/// `Hello` and reads `Welcome`. A refused connect, a write or read that
/// fails, or any other answer is `false`.
pub fn welcomed(sock: &Path) -> bool {
    let Ok(s) = connect_at(sock) else {
        return false;
    };
    if write_msg(&mut &s, &hello()).is_err() || set_read_timeout(&s, Some(LIVENESS)).is_err() {
        return false;
    }
    matches!(
        FrameReader::new(&s).read_msg::<ServerMsg>(),
        Ok(Some(ServerMsg::Welcome { .. }))
    )
}

/// Shell text printing an OSC 7 report of folder `path`.
pub fn osc7(path: &str) -> String {
    format!("printf '\\033]7;file://localhost%s\\007' '{path}'\n")
}

/// A program's OSC 7 report of folder `path`, as bytes for a scripted terminal's output.
pub fn osc7_report(path: &str) -> Vec<u8> {
    format!("\x1b]7;file://localhost{path}\x07").into_bytes()
}

/// A canonical temp dir (so `pwd` prints exactly this path).
pub fn canonical_tempdir() -> (TempDir, String) {
    let d = tempfile::tempdir().expect("tempdir");
    let p = d.path().canonicalize().expect("canonicalize");
    let s = p.to_str().expect("utf-8 path").to_owned();
    (d, s)
}

/// A view's scratch terminal as `(terminal, shown)`.
pub fn scratch_of(ws: &WorkspaceView) -> Option<(u64, bool)> {
    ws.scratch.as_ref().map(|s| (s.term.0, s.shown))
}

/// Starts terminals on real PTYs with `HOME` set to `home`, so a shell reads
/// no startup files of the user running the tests.
pub struct HomeSpawner {
    /// The `HOME` every terminal gets.
    pub home: PathBuf,
}

impl TerminalSpawner for HomeSpawner {
    fn spawn(
        &self,
        id: witty_core::TerminalId,
        mut spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        let home = self.home.to_str().expect("utf-8 home").to_owned();
        // Pin everything zsh and fish read config from to the temp HOME, so an
        // inherited ZDOTDIR or XDG_*_HOME cannot reach the user's own files.
        // The injection already set ZDOTDIR (to ours); zsh's original goes in
        // WITTY_ZSH_ZDOTDIR.
        spec.env.retain(|(k, _)| k != "WITTY_ZSH_ZDOTDIR");
        spec.env.push(("WITTY_ZSH_ZDOTDIR".into(), home.clone()));
        for (key, sub) in [
            ("XDG_CONFIG_HOME", ".config"),
            ("XDG_DATA_HOME", ".local/share"),
            ("XDG_STATE_HOME", ".local/state"),
            ("XDG_CACHE_HOME", ".cache"),
        ] {
            spec.env.push((key.into(), format!("{home}/{sub}")));
        }
        spec.env.push(("HOME".into(), home));
        PtySpawner.spawn(id, spec, sink)
    }

    fn adopt(
        &self,
        id: witty_core::TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        PtySpawner.adopt(id, spec, sink)
    }
}

#[derive(Default)]
struct GateState {
    open: bool,
    saved: Vec<Vec<SessionRecord>>,
    layout_saves: usize,
}

type Shared = Arc<(Mutex<GateState>, Condvar)>;

/// A [`SessionStore`] and [`LayoutStore`] whose `save` blocks until its [`Gate`] is released. A layout save is
/// counted in [`Gate::layout_saves`]; only Recently closed lists are kept.
pub struct GatedStore(Shared);

/// Opens a [`GatedStore`] and reads what it has saved.
pub struct Gate(Shared);

/// Releases its [`GatedStore`] when dropped.
pub struct ReleaseOnDrop(Shared);

impl GatedStore {
    /// A store and the gate that controls it.
    pub fn new() -> (GatedStore, Gate) {
        let shared: Shared = Arc::default();
        (GatedStore(Arc::clone(&shared)), Gate(shared))
    }
}

impl SessionStore for GatedStore {
    fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
        Ok(Vec::new())
    }

    fn save(&self, items: &[SessionRecord]) -> Result<(), StoreError> {
        let (lock, cond) = &*self.0;
        let mut state = lock.lock().expect("gate");
        while !state.open {
            state = cond.wait(state).expect("gate wait");
        }
        state.saved.push(items.to_vec());
        Ok(())
    }
}

impl LayoutStore for GatedStore {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        Ok(SavedLayout::default())
    }

    fn save(&self, _layout: &SavedLayout) -> Result<(), StoreError> {
        let (lock, cond) = &*self.0;
        let mut state = lock.lock().expect("gate");
        state.layout_saves += 1;
        while !state.open {
            state = cond.wait(state).expect("gate wait");
        }
        Ok(())
    }
}

impl Gate {
    /// Lets every blocked and future `save` through.
    pub fn release(&self) {
        let (lock, cond) = &*self.0;
        lock.lock().expect("gate").open = true;
        cond.notify_all();
    }

    /// The lists written so far, in order.
    pub fn saved(&self) -> Vec<Vec<SessionRecord>> {
        self.0.0.lock().expect("gate").saved.clone()
    }

    /// How many layout saves have started, finished or not.
    pub fn layout_saves(&self) -> usize {
        self.0.0.lock().expect("gate").layout_saves
    }
}

impl Gate {
    /// A guard that releases the store when dropped. Bind it after the
    /// [`TestServer`] so that, when a test fails early, it drops first and
    /// the server can exit instead of waiting on the blocked writer.
    pub fn release_on_drop(&self) -> ReleaseOnDrop {
        ReleaseOnDrop(Arc::clone(&self.0))
    }
}

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        Gate(Arc::clone(&self.0)).release();
    }
}
