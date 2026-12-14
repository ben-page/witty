//! An older server hands itself to a newer build's (ADR-0037, "The handoff"), seen from the older server: the
//! keeper's `HandoffRequested` reaches it as the keeper adapter delivers it (`KeeperEvents`), and the test plays the
//! new server on the other end of the socketpair. The server runs scripted terminals, the real agent host with its
//! hook socket, and holds real locks, as a server the keeper started does.
#![allow(clippy::expect_used, clippy::field_reassign_with_default)]

mod common;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::{
    Call, ClientOptions, FakeContext, FakeLog, LIVENESS, TestClient, TestServer, leaves,
    poll_until, script,
};
use jetty_agents::{AgentHost, AgentHostConfig, SystemProcesses};
use jetty_core::{
    ContextKey, LayoutStore, SavedLayout, SessionId, SessionRecord, SessionStore, StoreError,
    UnixSeconds,
};
use jetty_persist::{JsonConsentStore, JsonLayoutCodec, JsonLayoutStore, decode_layout};
use jetty_platform::{
    SeqStream, ServerLock, StateLock, lock_server, lock_state, recv_with_fds, send_with_fds,
    seq_pair, wait_readable,
};
use jetty_protocol::handoff::TAKEOVER_MAX_PACKET;
use jetty_protocol::handoff::{TAKEOVER_MAX_FDS, TAKEOVER_PROTO, Takeover, decode, encode};
use jetty_protocol::{
    AttachTo, ClientMsg, ClientPrefs, LaunchCwd, LaunchPlace, LaunchSpec, ServerMsg, WirePath,
    WireText, write_msg,
};
use jetty_pty::PAUSE_WAIT;
use jetty_pty::testing::ScriptedSpawner;
use jetty_server::{
    KeeperEvents, NoAgents, Orphan, Served, ServerConfig, ServerLocks, TerminalKeeper,
};

/// The newer client the keeper names: every window relaunches as it.
const NEW_CLIENT: &str = "/opt/new/jetty";

/// Counts the saves that reach a store it wraps.
#[derive(Clone, Default)]
struct Saves(Arc<AtomicUsize>);

impl Saves {
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

/// The layouts in `state`, each save counted.
struct CountedLayouts(JsonLayoutStore, Saves);

impl LayoutStore for CountedLayouts {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        self.0.load()
    }
    fn save(&self, layout: &SavedLayout) -> Result<(), StoreError> {
        self.1.0.fetch_add(1, Ordering::SeqCst);
        self.0.save(layout)
    }
}

/// Recently closed, kept nowhere, each save counted.
struct CountedSessions(Saves);

impl SessionStore for CountedSessions {
    fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
        Ok(Vec::new())
    }
    fn save(&self, _items: &[SessionRecord]) -> Result<(), StoreError> {
        self.0.0.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A keeper that records what the server says it can hand over (`ServerInfo`) and the terminals it closes, and holds
/// nothing.
#[derive(Clone, Default)]
struct InfoKeeper {
    said: Arc<std::sync::Mutex<Vec<bool>>>,
    closed: Arc<std::sync::Mutex<Vec<u64>>>,
}

impl InfoKeeper {
    /// What the server said, in order.
    fn said(&self) -> Vec<bool> {
        self.said.lock().expect("said").clone()
    }

    /// The terminals the server closed in the keeper, in order.
    fn closed(&self) -> Vec<u64> {
        self.closed.lock().expect("closed").clone()
    }
}

impl TerminalKeeper for InfoKeeper {
    fn register(&self, _id: jetty_core::TerminalId, _pid: u32, _fds: (OwnedFd, OwnedFd)) {}
    fn close(&self, id: jetty_core::TerminalId) {
        self.closed.lock().expect("closed").push(id.get());
    }
    fn take_orphans(&self) -> Vec<Orphan> {
        Vec::new()
    }
    fn keeps(&self) -> bool {
        false
    }
    fn can_hand_over(&self, can: bool) {
        self.said.lock().expect("said").push(can);
    }
}

/// An older server ready to be asked for an upgrade.
struct Older {
    server: TestServer,
    spawner: Arc<ScriptedSpawner>,
    keeper: KeeperEvents,
    runtime: PathBuf,
    layout_saves: Saves,
    session_saves: Saves,
    _locks: (ServerLock, StateLock),
    state: tempfile::TempDir,
    /// What it told the keeper it can hand over.
    info: InfoKeeper,
}

impl Older {
    /// A server holding its locks and a hook socket, waiting `takeover_wait` for the new server at each stage.
    fn start(takeover_wait: Duration) -> Self {
        Self::start_with(takeover_wait, |_| {})
    }

    /// Like [`start`](Self::start), the configuration then changed by `tweak`.
    fn start_with(takeover_wait: Duration, tweak: impl FnOnce(&mut ServerConfig)) -> Self {
        let state = tempfile::tempdir().expect("state dir");
        let (layout_saves, session_saves) = (Saves::default(), Saves::default());
        let mut keeper = None;
        let mut locks = None;
        let mut runtime = PathBuf::new();
        let info = InfoKeeper::default();
        let (server, spawner) = TestServer::scripted_in_runtime(state.path(), |cfg, dir| {
            cfg.keeper = Arc::new(info.clone());
            runtime = dir.to_path_buf();
            cfg.layouts = Box::new(CountedLayouts(
                JsonLayoutStore::new(state.path()),
                layout_saves.clone(),
            ));
            cfg.store = Box::new(CountedSessions(session_saves.clone()));
            cfg.intervals.takeover_wait = takeover_wait;
            cfg.layout_codec = Some(Arc::new(JsonLayoutCodec));
            keeper = Some(cfg.inbox.keeper_events());
            let host = AgentHost::start(
                Vec::new(),
                Box::new(JsonConsentStore::new(state.path())),
                Some(dir.join("hooks.sock")),
                Arc::new(cfg.inbox.agent_events()),
                Box::new(SystemProcesses::default()),
                AgentHostConfig::default(),
            )
            .expect("the agent host");
            cfg.agents = host;
            let (server, state_lock) = (
                lock_server(dir).expect("server lock"),
                lock_state(state.path()).expect("state lock"),
            );
            cfg.locks = Some(ServerLocks {
                server: copy(&server),
                state: copy(&state_lock),
            });
            locks = Some((server, state_lock));
            tweak(cfg);
        });
        Self {
            server,
            spawner,
            keeper: keeper.expect("the keeper's events"),
            runtime,
            layout_saves,
            session_saves,
            _locks: locks.expect("the locks"),
            state,
            info,
        }
    }

    /// The keeper asks for an upgrade; the new server's end of the channel.
    fn request(&self) -> Peer {
        let (ours, theirs) = seq_pair().expect("pair");
        self.keeper
            .handoff_requested(NEW_CLIENT.as_bytes().to_vec(), OwnedFd::from(ours));
        Peer {
            stream: theirs,
            buf: vec![0; TAKEOVER_MAX_PACKET],
        }
    }

    fn hooks(&self) -> PathBuf {
        self.runtime.join("hooks.sock")
    }
}

fn copy(fd: &impl std::os::fd::AsFd) -> OwnedFd {
    fd.as_fd().try_clone_to_owned().expect("copy")
}

/// The new server's end of the channel.
struct Peer {
    stream: SeqStream,
    buf: Vec<u8>,
}

/// The state part, as the new server reads it.
struct State {
    build: String,
    layout: Vec<u8>,
    /// Each terminal's screen, by id.
    screens: BTreeMap<u64, Vec<u8>>,
    fds: Vec<OwnedFd>,
}

impl Peer {
    fn send(&self, msg: &Takeover) {
        send_with_fds(&self.stream, &encode(msg).expect("encode"), &[]).expect("send");
    }

    /// The old server's next message and its descriptors; `None` once it closed the channel.
    fn recv(&mut self) -> Option<(Takeover, Vec<OwnedFd>)> {
        assert!(
            wait_readable(&self.stream, Some(LIVENESS)).expect("wait"),
            "the old server sent nothing"
        );
        let (n, fds) = match recv_with_fds(&self.stream, &mut self.buf, TAKEOVER_MAX_FDS) {
            Ok(got) => got,
            // Closed with what this end sent unread.
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => return None,
            Err(e) => panic!("receive: {e}"),
        };
        if n == 0 && fds.is_empty() {
            return None;
        }
        Some((decode(&self.buf[..n]).expect("decode"), fds))
    }

    fn recv_msg(&mut self) -> Takeover {
        let (msg, fds) = self.recv().expect("a message");
        assert!(fds.is_empty(), "{msg:?} carried descriptors");
        msg
    }

    /// Says `Hello` and reads the state part to its end.
    fn take_state(&mut self) -> State {
        self.send(&Takeover::Hello {
            proto: TAKEOVER_PROTO,
        });
        let Takeover::Welcome { proto, build } = self.recv_msg() else {
            panic!("no Welcome");
        };
        assert_eq!(proto, TAKEOVER_PROTO);
        let mut state = State {
            build: build.into_string(),
            layout: Vec::new(),
            screens: BTreeMap::new(),
            fds: Vec::new(),
        };
        let (mut layout_ended, mut ended) = (false, BTreeSet::new());
        loop {
            let (msg, fds) = self.recv().expect("the state part");
            match msg {
                Takeover::Layout { chunk, last } => {
                    assert!(fds.is_empty());
                    state.layout.extend_from_slice(&chunk);
                    if last {
                        layout_ended = true;
                    }
                }
                Takeover::Screen {
                    terminal,
                    chunk,
                    last,
                } => {
                    assert!(fds.is_empty());
                    assert!(
                        !ended.contains(&terminal.0),
                        "terminal {} sent past its last chunk",
                        terminal.0
                    );
                    state
                        .screens
                        .entry(terminal.0)
                        .or_default()
                        .extend_from_slice(&chunk);
                    if last {
                        ended.insert(terminal.0);
                    }
                }
                Takeover::Listeners => state.fds = fds,
                Takeover::StateDone => break,
                other => panic!("{other:?} in the state part"),
            }
        }
        assert!(layout_ended, "the layout ended");
        assert_eq!(
            ended.iter().copied().collect::<Vec<_>>(),
            state.screens.keys().copied().collect::<Vec<_>>(),
            "every screen ended"
        );
        state
    }

    /// Whether the old server closed the channel, its next read being its end.
    fn closed(&mut self) -> bool {
        self.recv().is_none()
    }
}

/// A window on a new workspace.
fn new_workspace(server: &TestServer) -> TestClient {
    server.connect_with(ClientOptions {
        attach: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        ..ClientOptions::default()
    })
}

/// A window showing only the Overview.
fn overview_window(server: &TestServer) -> TestClient {
    let mut c = server.connect_with(ClientOptions {
        attach: AttachTo::Overview,
        ..ClientOptions::default()
    });
    c.wait_overview(|_| true);
    c
}

/// The first terminal of the window's workspace, and the workspace.
fn first_terminal(c: &mut TestClient) -> (u64, u64) {
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    (leaves(&ws.tabs[0])[0], ws.id.0)
}

/// The window's next `Upgrading`.
fn upgrading(c: &mut TestClient) {
    c.wait_for("Upgrading", |_, m| matches!(m, ServerMsg::Upgrading));
}

/// The text of the window's next `UpgradeAborted`.
fn aborted(c: &mut TestClient) -> String {
    match c
        .wait_for("UpgradeAborted", |_, m| {
            matches!(m, ServerMsg::UpgradeAborted { .. })
        })
        .msg
    {
        ServerMsg::UpgradeAborted { text } => text.into_string(),
        _ => unreachable!(),
    }
}

/// How long a test watches for an answer that must not come. Only the failing direction depends on it: a server that
/// holds what it gets answers nothing however long it is watched, while one that does not answers well within it.
const QUIET: Duration = Duration::from_millis(300);

/// Watches `c` for [`QUIET`] and asserts no message `is_what` came: what it sent is held.
fn unanswered(c: &mut TestClient, what: &str, is_what: impl Fn(&ServerMsg) -> bool) {
    let until = Instant::now() + QUIET;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        if let Some(r) = c.next(left) {
            assert!(
                !is_what(&r.msg),
                "{what} came during the upgrade: {:?}",
                r.msg
            );
        } else if c.eof {
            return;
        }
    }
}

/// The new server says `Abort`.
fn abort(peer: &Peer) {
    peer.send(&Takeover::Abort {
        reason: WireText::cut("the test says no"),
    });
}

/// The window's `Relaunch`, as program and arguments, then the end of its connection.
fn relaunch(c: &mut TestClient) -> (String, Vec<String>) {
    let got = match c
        .wait_for("Relaunch", |_, m| matches!(m, ServerMsg::Relaunch { .. }))
        .msg
    {
        ServerMsg::Relaunch { exe, args } => (
            exe.into_string(),
            args.into_vec()
                .into_iter()
                .map(WireText::into_string)
                .collect(),
        ),
        _ => unreachable!(),
    };
    c.wait_eof();
    got
}

/// The file `fd` is open on, as device and inode.
fn file_of(fd: OwnedFd) -> (u64, u64) {
    let meta = std::fs::File::from(fd).metadata().expect("metadata");
    (meta.dev(), meta.ino())
}

/// The file at `path`, as device and inode.
fn file_at(path: &Path) -> (u64, u64) {
    let meta = std::fs::metadata(path).expect("metadata");
    (meta.dev(), meta.ino())
}

/// Step 1: every window (one without a workspace too) is told `Upgrading`, the readers pause after their batch,
/// window input is held and nothing starts a terminal: what the program writes meanwhile waits, unread.
#[test]
fn a_takeover_request_pauses_terminals_and_tells_windows() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let mut overview = overview_window(&older.server);
    let term = script(&older.spawner, t);
    let _peer = older.request();
    upgrading(&mut c);
    upgrading(&mut overview);
    // `Upgrading` comes before the pause; this answer, after the turn that paused.
    c.sync();
    assert!(term.is_paused(), "the reader was not paused");
    term.output(b"written-while-paused");
    c.type_str(t, "typed-while-paused");
    c.send(&ClientMsg::NewTab { cwd_from: None });
    // Held behind the two: not answered while the upgrade runs.
    c.send(&ClientMsg::Sync { id: u64::MAX });
    unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));
    assert!(term.take_written().is_empty(), "input reached the terminal");
    assert_eq!(older.spawner.specs().len(), 1, "a terminal started");
    assert!(
        !c.screen_text(t).contains("written-while-paused"),
        "output was read while paused"
    );
}

/// The router pauses every terminal itself: it asks each reader to pause, then waits for each against one deadline,
/// on its own thread, so hundreds of terminals start no thread each.
#[test]
fn pause_all_pauses_every_terminal_without_a_thread_each() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t1, _) = first_terminal(&mut c);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let view = c.wait_workspace(|w| w.tabs.len() == 3);
    let ts = [t1, leaves(&view.tabs[1])[0], leaves(&view.tabs[2])[0]];
    let _peer = older.request();
    upgrading(&mut c);
    c.sync();
    let router = Some("jetty-router".to_owned());
    for t in ts {
        let term = script(&older.spawner, t);
        assert!(term.is_paused(), "terminal {t} was not paused");
        assert_eq!(
            term.pause_calls(),
            [
                ("begin_pause", router.clone()),
                ("await_pause", router.clone())
            ],
            "terminal {t}"
        );
    }
}

/// Step 2: `Welcome` with this build, the layout as jetty-persist bytes (every id kept), each terminal's screen as
/// its emulator writes it, then the `server.sock` and `hooks.sock` listeners, `server.lock` and `state.lock`, and
/// `StateDone`. The layout is on disk before the new server could read it from there.
#[test]
fn the_state_part_sends_the_layout_each_screen_and_four_fds() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t1, ws) = first_terminal(&mut c);
    script(&older.spawner, t1).output(b"hello from one");
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let view = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&view.tabs[1])[0];
    script(&older.spawner, t2).output(b"hello from two");
    c.wait_screen(t2, "hello from two");
    let mut peer = older.request();
    let state = peer.take_state();

    assert_eq!(state.build, env!("CARGO_PKG_VERSION"));
    let layout = decode_layout(&state.layout).expect("jetty-persist's layout");
    assert_eq!(layout.workspaces.len(), 1);
    let saved = &layout.workspaces[0];
    assert_eq!(saved.id.map(jetty_core::WorkspaceId::get), Some(ws));
    let ids: Vec<u64> = saved
        .tabs
        .iter()
        .flat_map(|tab| tab.tree.terminals())
        .filter_map(|t| t.id.map(jetty_core::TerminalId::get))
        .collect();
    assert_eq!(ids, [t1, t2]);
    let disk = JsonLayoutStore::new(older.state.path())
        .load()
        .expect("on disk");
    assert_eq!(disk, layout, "the layout on disk is the one sent");

    assert_eq!(state.screens.keys().copied().collect::<Vec<_>>(), [t1, t2]);
    for t in [t1, t2] {
        let written = script(&older.spawner, t).shared().with(|s| s.state_as_vt());
        assert_eq!(state.screens[&t], written, "terminal {t}'s screen");
    }

    let [listener, hooks, lock_of_server, lock_of_state] =
        <[OwnedFd; 4]>::try_from(state.fds).expect("four descriptors");
    let addr = |fd: OwnedFd| {
        UnixListener::from(fd)
            .local_addr()
            .expect("address")
            .as_pathname()
            .map(Path::to_path_buf)
    };
    assert_eq!(addr(listener).as_deref(), Some(older.server.sock.as_path()));
    assert_eq!(addr(hooks), Some(older.hooks()));
    assert_eq!(
        file_of(lock_of_server),
        file_at(&older.runtime.join("server.lock"))
    );
    assert_eq!(
        file_of(lock_of_state),
        file_at(&older.state.path().join("state.lock"))
    );
}

/// Steps 4 and 6 (old side): on `Ready`, each window is sent `Relaunch` as its last message, the newer client with
/// `--attach-workspace <id>` (`--overview` for a window without a workspace); then `Released`, and the server
/// returns handed over, ending no terminal and saving nothing more.
#[test]
fn ready_relaunches_every_window_then_releases_and_exits_without_saving() {
    let mut older = Older::start(LIVENESS);
    let mut one = older.server.connect();
    let (t1, ws1) = first_terminal(&mut one);
    let mut two = new_workspace(&older.server);
    let (t2, ws2) = first_terminal(&mut two);
    let mut overview = overview_window(&older.server);
    let mut peer = older.request();
    let _state = peer.take_state();
    let (layouts_before, sessions_before) =
        (older.layout_saves.count(), older.session_saves.count());
    peer.send(&Takeover::Ready { kept_layout: true });

    let new = NEW_CLIENT.to_owned();
    let attach = |ws: u64| vec!["--attach-workspace".to_owned(), ws.to_string()];
    assert_eq!(relaunch(&mut one), (new.clone(), attach(ws1)));
    assert_eq!(relaunch(&mut two), (new.clone(), attach(ws2)));
    assert_eq!(
        relaunch(&mut overview),
        (new, vec!["--overview".to_owned()])
    );
    assert_eq!(peer.recv_msg(), Takeover::Released);
    assert_eq!(
        older.server.wait_result().expect("served"),
        Served::HandedOver
    );

    for t in [t1, t2] {
        let term = script(&older.spawner, t);
        assert_eq!(term.kills(), 0, "terminal {t} was killed");
        // Dropping a terminal's handle resumes and hangs it up: still paused, no handle was dropped.
        assert!(term.is_paused(), "terminal {t}'s handle was dropped");
    }
    assert_eq!(
        older.layout_saves.count(),
        layouts_before,
        "the layouts were saved"
    );
    assert_eq!(
        older.session_saves.count(),
        sessions_before,
        "Recently closed was saved"
    );
}

/// Step 6 (old side): the new server's `Abort` resumes the readers (what the program wrote meanwhile is read then),
/// tells every window `UpgradeAborted`, and the server serves as before: input and new terminals again.
#[test]
fn abort_resumes_terminals_and_tells_windows() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let term = script(&older.spawner, t);
    let mut peer = older.request();
    let _state = peer.take_state();
    term.output(b"written-while-paused");
    peer.send(&Takeover::Abort {
        reason: WireText::cut("the test says no"),
    });

    let text = aborted(&mut c);
    assert!(text.contains("the test says no"), "{text}");
    assert!(!term.is_paused(), "the reader was not resumed");
    c.wait_screen(t, "written-while-paused");
    assert!(peer.closed(), "the channel stays open");
    c.type_str(t, "typed-after");
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2);
    c.sync();
    assert_eq!(term.take_written(), b"typed-after");
}

/// Every stage before `Ready` is bounded: a new server that never says `Hello` is an abort once the bound passes; the
/// channel is closed and the readers resume. (The bound restarting at the state part is the router's, at a fake
/// clock: `router::takeover::tests`.)
#[test]
fn a_peer_that_never_says_hello_is_an_abort_after_the_bound() {
    // Any bound: the abort comes once it passed, however loaded the machine.
    let older = Older::start(Duration::from_millis(300));
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let term = script(&older.spawner, t);

    let mut silent = older.request();
    upgrading(&mut c);
    let text = aborted(&mut c);
    assert!(text.contains("did not answer"), "{text}");
    assert!(silent.closed(), "the channel stays open");
    assert!(!term.is_paused(), "the reader was not resumed");
    c.type_str(t, "typed-after");
    c.sync();
    assert_eq!(term.take_written(), b"typed-after");
}

/// Step 4: once released, the server stops accepting but the socket files stay, and the listeners the new server
/// received take the next connections, on both sockets.
#[test]
fn released_listeners_keep_their_socket_files() {
    let mut older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let _ = first_terminal(&mut c);
    let mut peer = older.request();
    let state = peer.take_state();
    peer.send(&Takeover::Ready { kept_layout: true });
    let _ = relaunch(&mut c);
    assert_eq!(peer.recv_msg(), Takeover::Released);
    assert_eq!(
        older.server.wait_result().expect("served"),
        Served::HandedOver
    );

    let mut fds = state.fds.into_iter();
    for path in [older.server.sock.clone(), older.hooks()] {
        assert!(path.exists(), "{} was removed", path.display());
        let listener = UnixListener::from(fds.next().expect("a listener"));
        let _client = UnixStream::connect(&path).expect("connect");
        listener
            .set_nonblocking(true)
            .expect("the connection is queued already");
        listener.accept().unwrap_or_else(|e| {
            panic!(
                "{}: the received listener took no connection: {e}",
                path.display()
            )
        });
    }
}

/// The pauses run at once under one bound; one that fails resumes the terminals paused and aborts, before the new
/// server got anything.
#[test]
fn a_terminal_that_does_not_pause_aborts_and_resumes_the_rest() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t1, _) = first_terminal(&mut c);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let view = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&view.tabs[1])[0];
    script(&older.spawner, t2).refuse_pause();
    let mut peer = older.request();
    let text = aborted(&mut c);
    assert!(
        text.contains(&format!("terminal {t2} did not pause")),
        "{text}"
    );
    assert!(
        !script(&older.spawner, t1).is_paused(),
        "terminal {t1} stays paused"
    );
    assert!(peer.closed(), "the channel stays open");
}

/// Input a terminal's program has not read yet, waiting in its writer, would be cut off when the old server exits:
/// the upgrade waits for every writer under one bound (`PAUSE_WAIT`), and one still waiting then aborts it, before
/// the new server got anything. The input is kept and reaches the program once, when it reads; a writer that went
/// idle lets the next upgrade run.
#[test]
fn input_a_program_has_not_read_aborts_the_upgrade_and_is_kept() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t1, _) = first_terminal(&mut c);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let view = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&view.tabs[1])[0];
    let (busy, idle) = (script(&older.spawner, t2), script(&older.spawner, t1));
    busy.stall_input();
    let paste = "p".repeat(200 * 1024);
    c.type_str(t2, &paste);
    c.type_str(t1, "read-at-once");
    c.sync();
    assert_eq!(idle.take_written(), b"read-at-once");

    let mut peer = older.request();
    let text = aborted(&mut c);
    assert!(
        text.contains(&format!("terminal {t2} has input it has not read")),
        "{text}"
    );
    assert!(peer.closed(), "the channel stays open");
    for (t, term) in [(t1, &idle), (t2, &busy)] {
        assert!(!term.is_paused(), "terminal {t} stays paused");
    }
    assert_eq!(
        String::from_utf8(busy.take_written()).expect("UTF-8"),
        paste,
        "the paste, whole and once"
    );

    // The program read it: nothing waits, and the upgrade runs.
    let mut peer = older.request();
    upgrading(&mut c);
    let state = peer.take_state();
    assert_eq!(
        state.screens.keys().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([t1, t2])
    );
}

/// The window's next word on the upgrade, `Upgrading` or `UpgradeAborted`.
fn first_word(c: &mut TestClient) -> ServerMsg {
    c.wait_for("Upgrading or UpgradeAborted", |_, m| {
        matches!(m, ServerMsg::Upgrading | ServerMsg::UpgradeAborted { .. })
    })
    .msg
}

/// Every window is told `Upgrading` before the terminals are paused, so it shows the overlay while the old server
/// waits for them: a pause that fails then aborts with `UpgradeAborted`, naming the terminal.
#[test]
fn a_window_hears_upgrading_before_a_terminal_fails_to_pause() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let _ = first_terminal(&mut c);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let view = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&view.tabs[1])[0];
    script(&older.spawner, t2).refuse_pause();
    let mut peer = older.request();
    let first = first_word(&mut c);
    assert!(matches!(first, ServerMsg::Upgrading), "{first:?}");
    let text = aborted(&mut c);
    assert!(
        text.contains(&format!("terminal {t2} did not pause")),
        "{text}"
    );
    assert!(peer.closed(), "the channel stays open");
}

/// The writers drain before the readers pause: a program that reads its input only while its terminal's reader runs
/// (a line editor blocked on writing its echo to a parked reader) has read what it was sent before the pause, so
/// nothing waits in its writer once paused, and the upgrade goes on.
#[test]
fn the_writers_drain_before_the_readers_pause() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t1, _) = first_terminal(&mut c);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let view = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&view.tabs[1])[0];
    let editor = script(&older.spawner, t2);
    editor.read_input_only_while_unpaused();
    c.type_str(t2, "typed-before");
    c.sync();

    let mut peer = older.request();
    let state = peer.take_state();
    assert_eq!(
        state.screens.keys().copied().collect::<BTreeSet<_>>(),
        BTreeSet::from([t1, t2])
    );
    let first = first_word(&mut c);
    assert!(matches!(first, ServerMsg::Upgrading), "{first:?}");
    assert_eq!(editor.take_written(), b"typed-before", "the input, once");
}

/// A writer whose program never reads still aborts the upgrade, within one bound for the writers: both waits share
/// `PAUSE_WAIT`, so the turn that begins the upgrade blocks at most twice that, the readers' pause included.
#[test]
fn input_never_read_still_aborts_within_one_writer_bound() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let (t, _) = first_terminal(&mut c);
    let busy = script(&older.spawner, t);
    busy.stall_input();
    c.type_str(t, "never-read");
    c.sync();

    let began = Instant::now();
    let mut peer = older.request();
    let text = aborted(&mut c);
    let took = began.elapsed();
    assert!(
        text.contains(&format!("terminal {t} has input it has not read")),
        "{text}"
    );
    assert!(
        took < 2 * PAUSE_WAIT + Duration::from_millis(500),
        "the upgrade's start took {took:?}"
    );
    assert!(peer.closed(), "the channel stays open");
    assert!(!busy.is_paused(), "terminal {t} stays paused");
}

/// Recently closed holds one session whose last command is `RERUN`.
struct OneClosed;

/// The command [`OneClosed`]'s session ran last.
const RERUN: &str = "echo RERUN-42";

impl SessionStore for OneClosed {
    fn load(&self) -> Result<Vec<SessionRecord>, StoreError> {
        Ok(vec![SessionRecord {
            id: SessionId::from(1),
            cwd: None,
            title: "bash".into(),
            closed_at_unix: UnixSeconds(1),
            last_command: Some(RERUN.to_owned()),
            agent: None,
            profile: None,
        }])
    }
    fn save(&self, _items: &[SessionRecord]) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A command still waiting to be typed into a reopened terminal would be lost when the old server exits: an upgrade
/// asked meanwhile is refused before any window is told `Upgrading`, naming the terminal, and nothing is paused.
#[test]
fn a_pending_rerun_refuses_the_upgrade() {
    let older = Older::start_with(LIVENESS, |cfg| cfg.store = Box::new(OneClosed));
    let mut c = older.server.connect();
    let (t1, _) = first_terminal(&mut c);
    c.send(&ClientMsg::ReopenClosed {
        session: SessionId::from(1).into(),
        rerun: true,
        launch: None,
    });
    let view = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&view.tabs[1])[0];

    let mut peer = older.request();
    let first = first_word(&mut c);
    let ServerMsg::UpgradeAborted { text } = first else {
        panic!("{first:?} before UpgradeAborted");
    };
    let text = text.into_string();
    assert!(
        text.contains(&format!("terminal {t2} has a command still to type")),
        "{text}"
    );
    assert!(peer.closed(), "the channel stays open");
    for t in [t1, t2] {
        assert!(
            !script(&older.spawner, t).is_paused(),
            "terminal {t} paused"
        );
    }
}

/// A change to a server's configuration before it starts.
type Tweak = fn(&mut ServerConfig);

/// A server tells the keeper, once, as it starts serving, whether it can hand itself over: only with its hook
/// socket, its locks and a layout codec. One that cannot says so, and a newer window offers Restart Now… for it,
/// not an Upgrade… that could only fail (ADR-0037).
#[test]
fn a_server_tells_the_keeper_whether_it_can_hand_over() {
    let said = |older: &Older| {
        poll_until("the server's word to the keeper", || {
            !older.info.said().is_empty()
        });
        // Said once: a second word would come with this window's attach, if at all.
        let _c = older.server.connect();
        older.info.said()
    };
    assert_eq!(said(&Older::start(LIVENESS)), [true], "with everything");
    let without: [(&str, Tweak); 3] = [
        ("locks", |cfg| cfg.locks = None),
        ("a layout codec", |cfg| cfg.layout_codec = None),
        ("a hook socket", |cfg| cfg.agents = Arc::new(NoAgents)),
    ];
    for (what, tweak) in without {
        assert_eq!(
            said(&Older::start_with(LIVENESS, tweak)),
            [false],
            "without {what}"
        );
    }
}

/// A window that attaches while an upgrade runs gets nothing until it ends: after an abort it attaches as asked.
#[test]
fn a_window_that_attaches_during_an_upgrade_waits_for_its_end() {
    let older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let _ = first_terminal(&mut c);
    let mut peer = older.request();
    upgrading(&mut c);
    let mut late = new_workspace(&older.server);
    let _state = peer.take_state();
    peer.send(&Takeover::Abort {
        reason: WireText::cut("no"),
    });
    let _ = aborted(&mut c);
    let (t, _) = first_terminal(&mut late);
    // Every window served is told of the abort before the ones that waited attach: one served during the upgrade
    // had `UpgradeAborted` queued before this `Sync`'s answer.
    let mut told = false;
    late.send(&ClientMsg::Sync { id: u64::MAX });
    late.wait_for("Synced", |_, m| {
        told |= matches!(m, ServerMsg::UpgradeAborted { .. });
        matches!(m, ServerMsg::Synced { id: u64::MAX })
    });
    assert!(!told, "a window was served during the upgrade");
    assert_eq!(older.spawner.specs().len(), 2, "the late window's terminal");
    assert!(!script(&older.spawner, t).is_paused());
}

/// Returns once the router holds `late`'s attach: `late`'s reader starts only after its attach was queued to the
/// router, so its answer to an invalid message (from the reader itself) means the attach is queued; `served`'s `Sync`,
/// queued after it and answered at once, means the router took it.
fn held(late: &mut TestClient, served: &mut TestClient) {
    late.send(&ClientMsg::Pace { refresh_hz: 0.0 });
    late.wait_for("the invalid message's notice", |_, m| {
        matches!(m, ServerMsg::Notice { .. })
    });
    served.sync();
}

/// Reads `c` to the end of its connection: no `Relaunch` came.
fn ends_without_relaunch(c: &mut TestClient) {
    let deadline = Instant::now() + LIVENESS;
    while !c.eof {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "connection was not closed");
        if let Some(r) = c.next(left) {
            assert!(
                !matches!(r.msg, ServerMsg::Relaunch { .. }),
                "a Relaunch came: {:?}",
                r.msg
            );
        }
    }
}

/// A window `c` closed with `WindowClosed` as its last message, and no `Relaunch`.
fn closed_without_relaunch(c: &mut TestClient) {
    ends_without_relaunch(c);
    assert!(c.window_closed, "no WindowClosed");
}

/// A window attached to `ws`.
fn attached_to(server: &TestServer, ws: u64) -> TestClient {
    server.connect_with(ClientOptions {
        attach: AttachTo::Workspace(jetty_protocol::WorkspaceId(ws)),
        ..ClientOptions::default()
    })
}

/// The handoff succeeds with the layout kept: a window that attached during it is relaunched too, not cut, on the
/// workspace its attach named, else on the Overview; a tray helper that attached during it is cut.
#[test]
fn a_window_that_attached_during_the_upgrade_is_relaunched_too() {
    let mut older = Older::start(LIVENESS);
    let mut one = older.server.connect();
    let (_, ws1) = first_terminal(&mut one);
    let mut peer = older.request();
    upgrading(&mut one);
    let mut named = attached_to(&older.server, ws1);
    let mut default = older.server.connect();
    let mut tray = older.server.connect_with(ClientOptions {
        attach: AttachTo::Tray,
        ..ClientOptions::default()
    });
    for late in [&mut named, &mut default, &mut tray] {
        held(late, &mut one);
    }
    let _state = peer.take_state();
    peer.send(&Takeover::Ready { kept_layout: true });

    let new = NEW_CLIENT.to_owned();
    let attach = vec!["--attach-workspace".to_owned(), ws1.to_string()];
    assert_eq!(relaunch(&mut one), (new.clone(), attach.clone()));
    assert_eq!(relaunch(&mut named), (new.clone(), attach));
    assert_eq!(relaunch(&mut default), (new, vec!["--overview".to_owned()]));
    ends_without_relaunch(&mut tray);
    assert_eq!(peer.recv_msg(), Takeover::Released);
    assert_eq!(
        older.server.wait_result().expect("served"),
        Served::HandedOver
    );
}

/// The handoff succeeds without the layout: exactly one connected window (a window that attached during it counts)
/// reopens on the Overview, and every other is closed with `WindowClosed` and no `Relaunch`. The survivor is the
/// window that reported focus most recently, else the lowest window id.
#[test]
fn without_the_layout_exactly_one_connected_window_reopens_and_the_rest_close() {
    let new = NEW_CLIENT.to_owned();
    let overview = vec!["--overview".to_owned()];

    // Focus came last to the second window, which then leaves during the handoff: of the other two, the one focused
    // more recently (the third, the higher id) survives.
    let mut older = Older::start(LIVENESS);
    let mut first = older.server.connect();
    let _ = first_terminal(&mut first);
    let mut second = new_workspace(&older.server);
    let _ = first_terminal(&mut second);
    let mut third = new_workspace(&older.server);
    let _ = first_terminal(&mut third);
    for w in [&mut first, &mut third, &mut second] {
        w.send(&ClientMsg::WindowFocused { focused: true });
        w.sync();
    }
    let mut peer = older.request();
    for w in [&mut first, &mut second, &mut third] {
        upgrading(w);
    }
    second.send(&ClientMsg::Detach);
    second.wait_eof();
    let _state = peer.take_state();
    peer.send(&Takeover::Ready { kept_layout: false });
    assert_eq!(relaunch(&mut third), (new.clone(), overview.clone()));
    closed_without_relaunch(&mut first);
    assert!(
        !second.window_closed,
        "the window that left was told nothing"
    );
    assert_eq!(peer.recv_msg(), Takeover::Released);
    assert_eq!(
        older.server.wait_result().expect("served"),
        Served::HandedOver
    );

    // No focus ever reported: the lowest window id survives; a later window and one that attached during the
    // handoff close.
    let mut older = Older::start(LIVENESS);
    let mut first = older.server.connect();
    let _ = first_terminal(&mut first);
    let mut second = new_workspace(&older.server);
    let _ = first_terminal(&mut second);
    let mut peer = older.request();
    upgrading(&mut first);
    upgrading(&mut second);
    let mut late = older.server.connect();
    held(&mut late, &mut first);
    let _state = peer.take_state();
    peer.send(&Takeover::Ready { kept_layout: false });
    assert_eq!(relaunch(&mut first), (new.clone(), overview.clone()));
    closed_without_relaunch(&mut second);
    closed_without_relaunch(&mut late);
    assert_eq!(peer.recv_msg(), Takeover::Released);
    assert_eq!(
        older.server.wait_result().expect("served"),
        Served::HandedOver
    );

    // Only a window that attached during the handoff is left: it survives.
    let mut older = Older::start(LIVENESS);
    let mut gone = older.server.connect();
    let _ = first_terminal(&mut gone);
    let mut peer = older.request();
    upgrading(&mut gone);
    let mut late = older.server.connect();
    held(&mut late, &mut gone);
    gone.send(&ClientMsg::Detach);
    gone.wait_eof();
    let _state = peer.take_state();
    peer.send(&Takeover::Ready { kept_layout: false });
    assert_eq!(relaunch(&mut late), (new, overview));
    assert_eq!(peer.recv_msg(), Takeover::Released);
    assert_eq!(
        older.server.wait_result().expect("served"),
        Served::HandedOver
    );
}

/// Step 4: the old server stops listening before any window is told to relaunch, so a window that relaunches at once
/// is never welcomed by the old server in its protocol: its connection waits in the socket's queue, and the new
/// server, holding the listener it was sent, takes it with its `Hello` unanswered.
#[test]
fn a_window_relaunched_at_once_waits_for_the_new_server() {
    let mut older = Older::start(LIVENESS);
    let mut c = older.server.connect();
    let _ = first_terminal(&mut c);
    let mut peer = older.request();
    let state = peer.take_state();
    peer.send(&Takeover::Ready { kept_layout: true });
    c.wait_for("Relaunch", |_, m| matches!(m, ServerMsg::Relaunch { .. }));
    // The window relaunched: its new client connects and says Hello at once.
    let relaunched = UnixStream::connect(&older.server.sock).expect("connect");
    write_msg(&mut &relaunched, &common::hello()).expect("Hello");
    assert_eq!(peer.recv_msg(), Takeover::Released);
    assert_eq!(
        older.server.wait_result().expect("served"),
        Served::HandedOver
    );
    // The old server has ended: anything it answered is here now. (One that answered would have taken the
    // connection, which the queue below would then lack.)
    relaunched.set_nonblocking(true).expect("nonblocking");
    let mut byte = [0u8; 1];
    let read = (&relaunched).read(&mut byte);
    assert!(
        matches!(&read, Err(e) if e.kind() == std::io::ErrorKind::WouldBlock),
        "the old server answered a relaunched window: {read:?}"
    );
    let listener = UnixListener::from(state.fds.into_iter().next().expect("the listener"));
    listener.set_nonblocking(true).expect("nonblocking");
    let mut want = Vec::new();
    write_msg(&mut want, &common::hello()).expect("encode");
    // The queue may hold the connection that woke the old accept thread, closed with nothing sent, before it.
    let hello = loop {
        let (mut conn, _) = listener
            .accept()
            .expect("the relaunched window waits in the queue");
        conn.set_nonblocking(false).expect("blocking");
        conn.set_read_timeout(Some(LIVENESS)).expect("timeout");
        let mut buf = vec![0u8; want.len()];
        if conn.read_exact(&mut buf).is_ok() {
            break buf;
        }
    };
    assert_eq!(
        hello, want,
        "the queued connection is the relaunched window's"
    );
}

/// A launch in a folder, as a new tab of a window with auto workspace per repo on: it waits for its folder's repo
/// lookup before it is placed.
fn launch_in(c: &TestClient, dir: &Path) {
    let mut prefs = ClientPrefs::default();
    prefs.auto_workspace_per_repo = true;
    c.send(&ClientMsg::SetPrefs(prefs));
    let mut spec = LaunchSpec::default();
    spec.cwd = LaunchCwd::Path(WirePath::new(dir.to_string_lossy()).expect("short"));
    c.send(&ClientMsg::Launch {
        spec,
        place: LaunchPlace::NewTab,
    });
}

/// Whether the router asked where a pending tab's folder is.
fn probed(log: &FakeLog) -> bool {
    log.wait_for(
        |calls| {
            calls
                .iter()
                .any(|c| matches!(c, Call::Locate(ContextKey::Probe(_), _)))
        },
        LIVENESS,
    )
}

/// Nothing starts a terminal during an upgrade: a launch pending as the upgrade begins starts no terminal when its
/// repo lookup is answered during it; the upgrade aborted, it is placed then.
#[test]
fn a_launch_pending_when_an_upgrade_begins_starts_no_terminal_until_it_ends() {
    let dir = tempfile::tempdir().expect("dir");
    let (mut fake, log) = FakeContext::new(HashMap::new());
    fake.gate_probes = true;
    let gate = fake.gate();
    gate.close();
    let older = Older::start_with(LIVENESS, |cfg| {
        cfg.context = Box::new(fake);
        cfg.intervals.placement_wait = LIVENESS * 3;
    });
    let mut c = older.server.connect();
    let _ = first_terminal(&mut c);
    launch_in(&c, dir.path());
    assert!(probed(&log), "the launch never waited for its lookup");
    let peer = older.request();
    upgrading(&mut c);
    // The lookup's answer reaches the router before this window's next message.
    gate.release();
    c.sync();
    c.sync();
    assert_eq!(
        older.spawner.specs().len(),
        1,
        "a terminal started during the upgrade"
    );
    drop(peer);
    let _ = aborted(&mut c);
    c.wait_workspace(|w| w.tabs.len() == 2);
    assert_eq!(older.spawner.specs().len(), 2);
}

/// What the window does in the moment before it reads `Upgrading` reaches the old server once the upgrade has begun:
/// held, not dropped. After an abort it is what a served window would have done.
mod held {
    use super::*;
    use jetty_protocol::{KeyCode, KeyEvent, KeyKind, KeyName, SearchQuery, TerminalId};

    fn enter(t: u64) -> ClientMsg {
        ClientMsg::Key {
            term: TerminalId::from(t),
            event: KeyEvent::new(KeyCode::Named(KeyName::Enter), KeyKind::Press),
        }
    }

    /// Keys typed before the window read `Upgrading` are held in order with the `Sync` behind them, and after an
    /// abort written once, in order, before the `Sync` is answered and before the window hears of the abort. (State:
    /// `abort_resumes_terminals_and_tells_windows`.)
    #[test]
    fn keys_sent_before_upgrading_was_read_are_written_once_in_order_after_an_abort() {
        let older = Older::start(LIVENESS);
        let mut c = older.server.connect();
        let (t, _) = first_terminal(&mut c);
        let term = script(&older.spawner, t);
        let mut peer = older.request();
        upgrading(&mut c);
        c.type_str(t, "ab");
        c.type_str(t, "c");
        c.send(&enter(t));
        c.send(&ClientMsg::Sync { id: 7 });
        let _state = peer.take_state();
        unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));
        assert!(term.take_written().is_empty(), "input reached the terminal");

        abort(&peer);
        let mut told = false;
        c.wait_for("Synced 7", |_, m| {
            told |= matches!(m, ServerMsg::UpgradeAborted { .. });
            matches!(m, ServerMsg::Synced { id: 7 })
        });
        assert_eq!(term.take_written(), b"abc\r");
        assert!(
            !told,
            "the window heard of the abort before its keys were written"
        );
        let _ = aborted(&mut c);
        c.sync();
        assert!(term.take_written().is_empty(), "written twice");
    }

    /// A query sent during the upgrade is answered after an abort. (State:
    /// `abort_resumes_terminals_and_tells_windows`.)
    #[test]
    fn a_query_held_during_a_handoff_is_answered_after_an_abort() {
        let older = Older::start(LIVENESS);
        let mut c = older.server.connect();
        let (t, _) = first_terminal(&mut c);
        script(&older.spawner, t).output(b"needle");
        c.wait_screen(t, "needle");
        c.wait_until("row starts", |c| c.row_starts.contains_key(&t));
        let at = c.row_starts[&t][0];
        let mut peer = older.request();
        upgrading(&mut c);
        c.send(&ClientMsg::Search {
            term: TerminalId::from(t),
            request: 5,
            query: SearchQuery::new(WireText::cut("needle"), at),
        });
        let _state = peer.take_state();
        unanswered(&mut c, "SearchResult", |m| {
            matches!(m, ServerMsg::SearchResult { .. })
        });

        abort(&peer);
        c.wait_for("SearchResult 5", |_, m| {
            matches!(m, ServerMsg::SearchResult { request: 5, .. })
        });
    }

    /// A size sent during the upgrade is the terminal's after an abort. (State:
    /// `abort_resumes_terminals_and_tells_windows`.)
    #[test]
    fn a_resize_held_during_a_handoff_applies_after_an_abort() {
        let older = Older::start(LIVENESS);
        let mut c = older.server.connect();
        let (t, _) = first_terminal(&mut c);
        let term = script(&older.spawner, t);
        let size = || term.shared().with(|s| s.size());
        let mut peer = older.request();
        upgrading(&mut c);
        c.send(&ClientMsg::Resize {
            term: TerminalId::from(t),
            cols: 101,
            rows: 31,
        });
        c.send(&ClientMsg::Sync { id: 3 });
        let _state = peer.take_state();
        unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));
        assert_ne!(size(), (101, 31), "resized during the upgrade");

        abort(&peer);
        c.wait_for("Synced 3", |_, m| matches!(m, ServerMsg::Synced { id: 3 }));
        assert_eq!(size(), (101, 31));
    }

    /// On success what was held goes: the window relaunches and the terminal gets nothing. (State:
    /// `ready_relaunches_every_window_then_releases_and_exits_without_saving`.)
    #[test]
    fn held_commands_go_when_the_upgrade_succeeds() {
        let mut older = Older::start(LIVENESS);
        let mut c = older.server.connect();
        let (t, _) = first_terminal(&mut c);
        let term = script(&older.spawner, t);
        let mut peer = older.request();
        upgrading(&mut c);
        c.type_str(t, "typed-during");
        let _state = peer.take_state();
        unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));
        peer.send(&Takeover::Ready { kept_layout: true });

        let _ = relaunch(&mut c);
        assert_eq!(peer.recv_msg(), Takeover::Released);
        assert_eq!(
            older.server.wait_result().expect("served"),
            Served::HandedOver
        );
        assert!(term.take_written().is_empty(), "input reached the terminal");
    }

    /// A window that detaches during the upgrade takes what it sent with it: nothing is written after the abort. One
    /// that attached during the upgrade and detaches before it ends is not attached after the abort: no workspace is
    /// made for it. (State: `abort_resumes_terminals_and_tells_windows`, with an Overview window to hear the abort,
    /// and the late window of `a_window_that_attaches_during_an_upgrade_waits_for_its_end`.)
    #[test]
    fn a_window_that_leaves_takes_its_held_commands_with_it() {
        let older = Older::start(LIVENESS);
        let mut c = older.server.connect();
        let (t, _) = first_terminal(&mut c);
        let mut overview = overview_window(&older.server);
        let term = script(&older.spawner, t);
        let mut peer = older.request();
        upgrading(&mut c);
        c.type_str(t, "typed-then-gone");
        c.send(&ClientMsg::Detach);
        let mut late = new_workspace(&older.server);
        late.send(&ClientMsg::Sync { id: 1 });
        late.send(&ClientMsg::Detach);
        // Cut once it left, before the abort below.
        late.wait_eof();
        let _state = peer.take_state();

        abort(&peer);
        let _ = aborted(&mut overview);
        overview.sync();
        assert!(term.take_written().is_empty(), "input reached the terminal");
        assert_eq!(
            older.spawner.specs().len(),
            1,
            "a workspace was made for the window that left"
        );
    }

    /// Past `HELD_COMMANDS` (64) commands of one window, the rest are dropped: after an abort the first 64 bytes of 65
    /// one-byte `Text`s. (State: `abort_resumes_terminals_and_tells_windows`.)
    #[test]
    fn held_commands_past_the_bound_are_dropped() {
        let older = Older::start(LIVENESS);
        let mut c = older.server.connect();
        let (t, _) = first_terminal(&mut c);
        let term = script(&older.spawner, t);
        let typed: String = (0..65u8).map(|i| char::from(b'A' + i % 26)).collect();
        let mut peer = older.request();
        upgrading(&mut c);
        for ch in typed.chars() {
            c.type_str(t, &ch.to_string());
        }
        let _state = peer.take_state();
        unanswered(&mut c, "a write", |_| false);

        abort(&peer);
        let _ = aborted(&mut c);
        c.sync();
        assert_eq!(
            String::from_utf8(term.take_written()).expect("UTF-8"),
            typed[..64]
        );
    }

    /// An abort replays what it held once and keeps nothing: a second upgrade, aborted too, writes nothing more.
    /// (State: `abort_resumes_terminals_and_tells_windows`, twice.)
    #[test]
    fn a_second_handoff_after_an_abort_holds_nothing_from_the_first() {
        let older = Older::start(LIVENESS);
        let mut c = older.server.connect();
        let (t, _) = first_terminal(&mut c);
        let term = script(&older.spawner, t);
        let mut peer = older.request();
        upgrading(&mut c);
        c.type_str(t, "x");
        let _state = peer.take_state();
        unanswered(&mut c, "a write", |_| false);
        abort(&peer);
        let _ = aborted(&mut c);
        c.sync();

        let mut peer = older.request();
        upgrading(&mut c);
        let _state = peer.take_state();
        abort(&peer);
        let _ = aborted(&mut c);
        c.sync();
        let mut written = term.take_written();
        c.sync();
        written.extend(term.take_written());
        assert_eq!(written, b"x", "the byte, once in all");
    }

    /// A window on a new workspace whose only terminal runs a launched command, and that terminal.
    fn launched(server: &TestServer) -> (TestClient, u64) {
        let mut spec = LaunchSpec::default();
        spec.profile = jetty_protocol::WireName::cut("Test");
        spec.command = common::args(&["failing-prog"]);
        let mut c = server.connect_with(ClientOptions {
            attach: AttachTo::NewWorkspace {
                cwd_from: None,
                name: None,
            },
            launch: Some(spec),
            ..ClientOptions::default()
        });
        let (t, _) = first_terminal(&mut c);
        (c, t)
    }

    /// Waits for the notice that `c`'s launched command failed right after starting, then for the shell kept open in
    /// its place; the shell's terminal.
    fn kept_open(c: &mut TestClient, failed: u64) -> u64 {
        c.wait_until("the quick-exit notice", |c| {
            c.notices.iter().any(|n| n.contains("exited with status 1"))
        });
        let ws = c.wait_workspace(|w| w.tabs.len() == 1 && !leaves(&w.tabs[0]).contains(&failed));
        leaves(&ws.tabs[0])[0]
    }

    /// A program that ends during the upgrade stays listed until the upgrade ends, so the list of terminals the new
    /// server takes stays whole: the keeper is not told to close it and nothing starts in its place, though it is a
    /// launched command that failed at once, its workspace's only terminal. After an abort it ends as usual: the keeper
    /// closes it, Recently closed lists it, and a shell is kept open in its place. (State:
    /// `abort_resumes_terminals_and_tells_windows`, its only terminal exiting as it is paused.)
    #[test]
    fn a_program_that_exits_during_a_handoff_stays_listed_until_it_ends() {
        let older = Older::start(LIVENESS);
        let mut overview = overview_window(&older.server);
        let (mut c, t) = launched(&older.server);
        script(&older.spawner, t).exit_at_the_pause(Some(1));
        let mut peer = older.request();
        upgrading(&mut c);
        // The exit was reported as the terminal paused, before the thread that sends the state part started: this
        // answer comes after it was handled.
        let _state = peer.take_state();
        overview.sync();
        assert_eq!(older.info.closed(), [] as [u64; 0], "closed in the keeper");
        assert_eq!(older.spawner.specs().len(), 1, "a terminal started");
        assert!(
            overview.closed.as_ref().is_none_or(Vec::is_empty),
            "Recently closed lists it during the upgrade"
        );
        unanswered(&mut c, "WindowClosed or a notice", |m| {
            matches!(m, ServerMsg::WindowClosed | ServerMsg::Notice { .. })
        });

        abort(&peer);
        poll_until("the keeper closes it", || older.info.closed() == [t]);
        overview.wait_until("Recently closed lists it", |o| {
            o.closed.as_ref().is_some_and(|s| !s.is_empty())
        });
        let _ = kept_open(&mut c, t);
        assert_eq!(older.spawner.specs().len(), 2, "the kept shell");
    }

    /// A launched command that fails at once during an upgrade is judged by when it ended, not by when the upgrade
    /// ended: after an abort that comes past `quick_exit`, its window is still told and keeps a shell. (State:
    /// `a_program_that_exits_during_a_handoff_stays_listed_until_it_ends`, the upgrade outlasting `quick_exit`.)
    #[test]
    fn a_quick_exit_during_a_handoff_is_timed_from_the_exit_not_the_abort() {
        let quick_exit = Duration::from_millis(500);
        let older = Older::start_with(LIVENESS, |cfg| cfg.intervals.quick_exit = quick_exit);
        let (mut c, t) = launched(&older.server);
        script(&older.spawner, t).exit_at_the_pause(Some(1));
        let mut peer = older.request();
        upgrading(&mut c);
        let _state = peer.take_state();
        // The upgrade outlasts `quick_exit`, counted from the launch.
        std::thread::sleep(quick_exit + QUIET);

        abort(&peer);
        let _ = kept_open(&mut c, t);
        assert_eq!(older.spawner.specs().len(), 2, "the kept shell");
    }

    /// Nothing is saved while the upgrade runs: an exit and a held `CloseTab` queue no save of Recently closed until
    /// the abort. (State: `abort_resumes_terminals_and_tells_windows`, with two tabs.)
    #[test]
    fn nothing_is_saved_while_a_handoff_runs() {
        let older = Older::start(LIVENESS);
        let mut c = older.server.connect();
        let (t1, _) = first_terminal(&mut c);
        c.send(&ClientMsg::NewTab { cwd_from: None });
        let view = c.wait_workspace(|w| w.tabs.len() == 2);
        let tab2 = view.tabs[1].id;
        let mut overview = overview_window(&older.server);
        script(&older.spawner, t1).exit_at_the_pause(Some(0));
        let before = older.session_saves.count();
        let mut peer = older.request();
        upgrading(&mut c);
        let _state = peer.take_state();
        // After the exit was handled (see `a_program_that_exits_during_a_handoff_stays_listed_until_it_ends`).
        overview.sync();
        c.send(&ClientMsg::CloseTab { tab: tab2 });
        c.send(&ClientMsg::Sync { id: 9 });
        unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));
        assert_eq!(
            older.session_saves.count(),
            before,
            "saved during the upgrade"
        );

        abort(&peer);
        poll_until("Recently closed saved", || {
            older.session_saves.count() > before
        });
        let _ = aborted(&mut overview);
    }

    /// A stop during the upgrade ends it without serving what waited: no tab is placed, nothing held is written and
    /// no shell starts, not even one kept open for a launched command that failed at once, and the server ends as a
    /// stop does. (State: `a_launch_pending_when_an_upgrade_begins_starts_no
    /// _terminal_until_it_ends`.)
    #[test]
    fn a_stop_during_a_handoff_starts_no_shell_and_writes_no_held_input() {
        let dir = tempfile::tempdir().expect("dir");
        let (mut fake, log) = FakeContext::new(HashMap::new());
        fake.gate_probes = true;
        let gate = fake.gate();
        gate.close();
        let mut older = Older::start_with(LIVENESS, |cfg| {
            cfg.context = Box::new(fake);
            cfg.intervals.placement_wait = LIVENESS * 3;
        });
        let mut c = older.server.connect();
        let (t, _) = first_terminal(&mut c);
        let term = script(&older.spawner, t);
        // A launched command that fails at once as the upgrade pauses it, its workspace's only terminal: no shell is
        // kept open in its place on the way out.
        let (_l, failing) = launched(&older.server);
        script(&older.spawner, failing).exit_at_the_pause(Some(1));
        launch_in(&c, dir.path());
        assert!(probed(&log), "the launch never waited for its lookup");
        let _peer = older.request();
        upgrading(&mut c);
        // The lookup's answer reaches the router before this window's next message: the placement waits.
        gate.release();
        c.sync();
        c.send(&ClientMsg::NewTab { cwd_from: None });
        c.type_str(t, "typed-during");
        c.send(&ClientMsg::Sync { id: 9 });
        unanswered(&mut c, "Synced", |m| matches!(m, ServerMsg::Synced { .. }));

        older.server.stop();
        assert_eq!(older.server.wait_result().expect("served"), Served::Stopped);
        assert_eq!(older.spawner.specs().len(), 2, "a terminal started");
        assert!(term.take_written().is_empty(), "input reached the terminal");
    }
}
