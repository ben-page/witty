//! A newer build's server takes over from an older one (ADR-0037, "The handoff" and "Fallback steps"), seen from the
//! new server (`witty_server::take_over`): the test plays the older server on the other end of the handoff channel,
//! and the keeper, which hands over scripted terminals (real ones in `real_pty`). The older server's process is a
//! stand-in child (`sleep`): the new server waits for its exit before it binds listeners of its own.
//!
//! The tests stay in one file: each plays the same takeover from the new server's end, on one harness (`Old`,
//! `Peer`, `Keeper`); those on real PTYs are their own module (`real_pty`).
#![allow(clippy::expect_used)]

mod common;

use std::io::ErrorKind;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{ClientOptions, LIVENESS, TestServer, leaves, poll_until, script, send_hello};
use crossbeam_channel::{Sender, unbounded};
use witty_core::{
    LayoutCodec, LayoutStore, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace,
    SplitDir, TabId, TerminalId as CoreTerminalId, WorkspaceId as CoreWorkspaceId,
};
use witty_persist::{JsonLayoutCodec, JsonLayoutStore};
use witty_platform::{
    Listener, SeqStream, ServerLock, StateLock, listen_at, listener_fd, listener_into_fd,
    lock_server, lock_state, recv_with_fds, send_with_fds, seq_pair, set_read_timeout,
    socket_path_in, wait_readable,
};
use witty_protocol::handoff::TAKEOVER_MAX_PACKET;
use witty_protocol::handoff::{TAKEOVER_MAX_FDS, TAKEOVER_PROTO, Takeover, decode, encode};
use witty_protocol::{
    AttachTo, ClientMsg, FrameReader, OverviewRequest, ServerMsg, WireVec, WorkspaceId,
};
use witty_pty::testing::ScriptedSpawner;
use witty_server::{
    BindOwn, Listeners, Orphan, Served, ServerConfig, ServerLocks, TakeIncomplete, TakenOrphans,
    TakeoverStage, TerminalKeeper, Upgrade,
};

/// What the keeper was asked, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Register(u64),
    Close(u64),
    TakeOrphans,
    TakeTerminals(u32),
    /// `TakeOverResult`, and whether the takeover succeeded.
    Result(bool),
    /// `ServerInfo`: whether the server can hand itself over.
    CanHandOver(bool),
}

/// A keeper holding the older server's terminals for the new one, recording what it is asked.
#[derive(Default)]
struct Keeper {
    terminals: Mutex<Vec<Orphan>>,
    /// The list is handed over without its end (`OrphansDone` never came: a slow or lost keeper).
    incomplete: bool,
    calls: Mutex<Vec<Call>>,
    texts: Mutex<Vec<String>>,
}

impl Keeper {
    fn calls(&self) -> Vec<Call> {
        self.calls.lock().expect("calls").clone()
    }

    fn call(&self, call: Call) {
        self.calls.lock().expect("calls").push(call);
    }

    /// Waits until the new server reported how the takeover ended; whether it succeeded, and its text.
    fn result(&self) -> (bool, String) {
        poll_until("the takeover's result", || {
            self.calls().iter().any(|c| matches!(c, Call::Result(_)))
        });
        let ok = self.calls().contains(&Call::Result(true));
        (ok, self.texts.lock().expect("texts").join("\n"))
    }
}

impl TerminalKeeper for Keeper {
    fn register(&self, id: CoreTerminalId, _pid: u32, _fds: (OwnedFd, OwnedFd)) {
        self.call(Call::Register(id.get()));
    }

    fn close(&self, id: CoreTerminalId) {
        self.call(Call::Close(id.get()));
    }

    fn take_orphans(&self) -> TakenOrphans {
        self.call(Call::TakeOrphans);
        TakenOrphans {
            orphans: Vec::new(),
            ended: Vec::new(),
            whole: true,
        }
    }

    fn keeps(&self) -> bool {
        true
    }

    fn take_terminals(&self, from: u32) -> Result<Vec<Orphan>, TakeIncomplete> {
        self.call(Call::TakeTerminals(from));
        let taken = std::mem::take(&mut *self.terminals.lock().expect("terminals"));
        if self.incomplete {
            return Err(TakeIncomplete("no OrphansDone in time".to_owned()));
        }
        Ok(taken)
    }

    fn takeover_result(&self, ok: bool, text: &str) {
        self.texts.lock().expect("texts").push(text.to_owned());
        self.call(Call::Result(ok));
    }

    fn can_hand_over(&self, can: bool) {
        self.call(Call::CanHandOver(can));
    }
}

#[test]
fn upgrade_keeper_contract() {
    use witty_server::testing::keeper;

    let k = Keeper::default();
    keeper::empty_start(&k, true);
    keeper::registration(&k, || None);
    assert_eq!(
        k.calls(),
        [
            Call::TakeOrphans,
            Call::Close(2),
            Call::Register(3),
            Call::Close(3)
        ]
    );

    for incomplete in [false, true] {
        let (live, exits) = orphans(&[5]);
        let k = Keeper {
            terminals: Mutex::new(live),
            incomplete,
            ..Keeper::default()
        };
        if incomplete {
            keeper::refused_upgrade(&k);
        } else {
            let taken = keeper::upgrade(&k, 4321, &[(5, 4005)]);
            exits[0].send(Some(0)).expect("exit");
            keeper::exited(&taken[0], Some(0));
        }
        k.takeover_result(!incomplete, "result");
        assert_eq!(
            k.calls(),
            [Call::TakeTerminals(4321), Call::Result(!incomplete)]
        );
        assert_eq!(k.result(), (!incomplete, "result".into()));
    }
}

/// A stand-in descriptor: a scripted terminal opens no PTY.
fn null() -> OwnedFd {
    std::fs::File::open("/dev/null").expect("/dev/null").into()
}

/// The keeper's terminals `ids`, on stand-in descriptors, and the senders of their exit codes.
fn orphans(ids: &[u64]) -> (Vec<Orphan>, Vec<Sender<Option<i32>>>) {
    ids.iter()
        .map(|&id| {
            let (tx, exit) = unbounded();
            let orphan = Orphan {
                id: CoreTerminalId::from(id),
                pid: 4000 + u32::try_from(id).expect("small id"),
                master: null(),
                pidfd: null(),
                exit,
            };
            (orphan, tx)
        })
        .unzip()
}

fn copy(fd: BorrowedFd<'_>) -> OwnedFd {
    fd.try_clone_to_owned().expect("copy")
}

/// The older server: its runtime and state folders, its listeners and locks, and its process.
struct Old {
    runtime: tempfile::TempDir,
    state: tempfile::TempDir,
    sock: PathBuf,
    /// The `server.sock` and `hooks.sock` listeners, `server.lock` and `state.lock`, until it lets go of them.
    held: Option<(Listener, Listener, ServerLock, StateLock)>,
    process: Child,
}

impl Old {
    fn start() -> Self {
        let runtime = tempfile::Builder::new()
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir()
            .expect("runtime dir");
        let state = tempfile::tempdir().expect("state dir");
        let sock = socket_path_in(runtime.path());
        let held = (
            listen_at(&sock).expect("the server socket"),
            listen_at(&runtime.path().join("hooks.sock")).expect("the hook socket"),
            lock_server(runtime.path()).expect("the server lock"),
            lock_state(state.path()).expect("the state lock"),
        );
        let process = Command::new("sleep")
            .arg("60")
            .stdin(Stdio::null())
            .spawn()
            .expect("the old server's stand-in process");
        Self {
            runtime,
            state,
            sock,
            held: Some(held),
            process,
        }
    }

    fn pid(&self) -> u32 {
        self.process.id()
    }

    /// Copies of what the state part hands over: the listeners, then the locks.
    fn handed_fds(&self) -> Vec<OwnedFd> {
        let (server, hooks, server_lock, state_lock) = self.held.as_ref().expect("still held");
        vec![
            copy(listener_fd(server)),
            copy(listener_fd(hooks)),
            copy(server_lock.as_fd()),
            copy(state_lock.as_fd()),
        ]
    }

    /// Lets go of everything and exits, as after `Released`: the listeners close with their socket files kept.
    fn exit(&mut self) {
        if let Some((server, hooks, server_lock, state_lock)) = self.held.take() {
            drop(listener_into_fd(server));
            drop(listener_into_fd(hooks));
            // The state lock first, the production order (`apps/server/src/main.rs`: taken after the server lock).
            drop(state_lock);
            drop(server_lock);
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
    }

    /// What the new server binds when it was handed no listeners: its own, in the same folders.
    fn bind_own(&self) -> BindOwn {
        let (runtime, state) = (
            self.runtime.path().to_path_buf(),
            self.state.path().to_path_buf(),
        );
        Box::new(move || bind(&runtime, &state).map_err(|e| e.to_string()))
    }
}

fn bind(runtime: &Path, state: &Path) -> Result<Listeners, witty_platform::PlatformError> {
    let deadline = Instant::now() + LIVENESS;
    let server = while_held(deadline, || listen_at(&socket_path_in(runtime)))?;
    let hooks = while_held(deadline, || listen_at(&runtime.join("hooks.sock")))?;
    let server_lock = while_held(deadline, || lock_server(runtime))?;
    let state_lock = while_held(deadline, || lock_state(state))?;
    Ok(Listeners {
        server,
        hooks: Some(hooks),
        locks: Some(ServerLocks {
            server: copy(server_lock.as_fd()),
            state: copy(state_lock.as_fd()),
        }),
    })
}

/// `take`, tried again while another open file holds what it takes, until `deadline` (`bind` gives all four its one
/// `LIVENESS` deadline): a child another test forks while the older server holds its listeners and locks keeps a copy
/// of each until its `exec` closes it (close-on-exec). An `flock` belongs to the open file, so a copy holds the lock
/// as the original did. The copies go in no order of ours, so each is waited for, as a real server's start waits out
/// a finishing one.
fn while_held<T>(
    deadline: Instant,
    take: impl Fn() -> Result<T, witty_platform::PlatformError>,
) -> Result<T, witty_platform::PlatformError> {
    loop {
        match take() {
            Err(
                witty_platform::PlatformError::AlreadyRunning { .. }
                | witty_platform::PlatformError::StateInUse { .. },
            ) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            other => return other,
        }
    }
}

impl Drop for Old {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// The older server's end of the handoff channel.
struct Peer {
    stream: SeqStream,
    buf: Vec<u8>,
}

impl Peer {
    fn send(&self, msg: &Takeover, fds: &[OwnedFd]) {
        self.try_send(msg, fds).expect("send");
    }

    /// [`send`](Self::send) for a message the new server may already have stopped reading.
    fn try_send(&self, msg: &Takeover, fds: &[OwnedFd]) -> std::io::Result<()> {
        let fds: Vec<BorrowedFd<'_>> = fds.iter().map(AsFd::as_fd).collect();
        send_with_fds(&self.stream, &encode(msg).expect("encode"), &fds)
    }

    /// The older server ends the upgrade for `reason`: says `Abort`, then shuts the channel down.
    fn abort_and_close(&self, reason: &str) {
        let reason = witty_protocol::WireText::cut(reason);
        self.send(&Takeover::Abort { reason }, &[]);
        self.stream
            .shutdown(std::net::Shutdown::Both)
            .expect("shut down");
    }

    /// The new server's next message; `None` once it closed the channel.
    fn recv(&mut self) -> Option<Takeover> {
        assert!(
            wait_readable(&self.stream, Some(LIVENESS)).expect("wait"),
            "the new server sent nothing"
        );
        let (n, fds) = match recv_with_fds(&self.stream, &mut self.buf, TAKEOVER_MAX_FDS) {
            Ok(got) => got,
            Err(e) if e.kind() == ErrorKind::ConnectionReset => return None,
            Err(e) => panic!("receive: {e}"),
        };
        if n == 0 && fds.is_empty() {
            return None;
        }
        assert!(fds.is_empty(), "the new server sent descriptors");
        Some(decode(&self.buf[..n]).expect("decode"))
    }

    fn expect_hello(&mut self) {
        assert_eq!(
            self.recv(),
            Some(Takeover::Hello {
                proto: TAKEOVER_PROTO
            })
        );
    }

    /// `Welcome`, the layout `layout`, each terminal's screen, the listeners and locks `fds`, `StateDone`.
    fn hand_over(&self, layout: &[u8], screens: &[(u64, &[u8])], fds: &[OwnedFd]) {
        self.send(
            &Takeover::Welcome {
                proto: TAKEOVER_PROTO,
                build: witty_protocol::WireText::cut("old"),
            },
            &[],
        );
        let chunk = |bytes: &[u8]| WireVec::try_new(bytes.to_vec()).expect("one chunk");
        self.send(
            &Takeover::Layout {
                chunk: chunk(layout),
                last: true,
            },
            &[],
        );
        for (t, screen) in screens {
            self.send(
                &Takeover::Screen {
                    terminal: witty_protocol::TerminalId(*t),
                    chunk: chunk(screen),
                    last: true,
                },
                &[],
            );
        }
        self.send(&Takeover::Listeners, fds);
        self.send(&Takeover::StateDone, &[]);
    }

    /// The new server's answer once it holds the state: `Ready`'s `kept_layout`; fails on anything else.
    fn ready(&mut self) -> bool {
        match self.recv() {
            Some(Takeover::Ready { kept_layout }) => kept_layout,
            other => panic!("expected Ready, got {other:?}"),
        }
    }

    /// The new server gives up: `Abort`'s reason; fails on anything else.
    fn abort(&mut self) -> String {
        match self.recv() {
            Some(Takeover::Abort { reason }) => reason.into_string(),
            other => panic!("expected Abort, got {other:?}"),
        }
    }
}

/// The new server, its terminals, its keeper and its end of the channel's peer.
struct New {
    server: TestServer,
    spawner: Arc<ScriptedSpawner>,
    keeper: Arc<Keeper>,
    peer: Peer,
    _exits: Vec<Sender<Option<i32>>>,
}

/// A new server taking over from `old`, the keeper holding terminals `ids` for it; `tweak` changes its
/// configuration and the upgrade before it starts.
fn start(old: &Old, ids: &[u64], tweak: impl FnOnce(&mut ServerConfig, &mut Upgrade)) -> New {
    start_keeping(old, ids, false, tweak)
}

/// [`start`], the keeper handing the terminals over without the end of their list when `incomplete`.
fn start_keeping(
    old: &Old,
    ids: &[u64],
    incomplete: bool,
    tweak: impl FnOnce(&mut ServerConfig, &mut Upgrade),
) -> New {
    let (held, exits) = orphans(ids);
    let keeper = Arc::new(Keeper {
        terminals: Mutex::new(held),
        incomplete,
        ..Keeper::default()
    });
    let spawner = ScriptedSpawner::new();
    let mut cfg = ServerConfig::for_tests();
    cfg.spawner = spawner.clone();
    cfg.keeper = keeper.clone();
    cfg.layouts = Box::new(JsonLayoutStore::new(old.state.path()));
    cfg.layout_codec = Some(Arc::new(JsonLayoutCodec));
    let (theirs, ours) = seq_pair().expect("pair");
    let mut upgrade = Upgrade {
        channel: ours,
        old: old.pid(),
        bind_own: old.bind_own(),
        install_integration: Box::new(|| None),
        fail_at: None,
        speaks: TAKEOVER_PROTO,
    };
    tweak(&mut cfg, &mut upgrade);
    let server = TestServer::taking_over(&old.sock, old.state.path(), cfg, upgrade);
    New {
        server,
        spawner,
        keeper,
        peer: Peer {
            stream: theirs,
            buf: vec![0; TAKEOVER_MAX_PACKET],
        },
        _exits: exits,
    }
}

fn saved(id: u64) -> SavedTerminal {
    SavedTerminal {
        id: Some(CoreTerminalId::from(id)),
        cwd: Some("/".into()),
        title: format!("saved {id}"),
        ..SavedTerminal::default()
    }
}

/// Workspace `ws` "work": tab 8, split between terminals 5 and 6.
fn layout(ws: u64) -> SavedLayout {
    SavedLayout {
        workspaces: vec![SavedWorkspace {
            id: Some(CoreWorkspaceId::from(ws)),
            name: "work".into(),
            renamed: true,
            directory: None,
            repo: None,
            tabs: vec![SavedTab {
                layers: Vec::new(),
                id: Some(TabId::from(8)),
                content: witty_core::TabContent::Terminals {
                    layout: SavedPane::Split {
                        dir: SplitDir::Right,
                        ratio: 0.5,
                        a: Box::new(SavedPane::Leaf(saved(5))),
                        b: Box::new(SavedPane::Leaf(saved(6))),
                    },
                    focused: 0,
                },
                custom_title: None,
            }],
            active_tab: 0,
            scratch: None,
            shown: false,
        }],
    }
}

const SCREENS: [(u64, &[u8]); 2] = [(5, b"hello five"), (6, b"hello six")];

/// Says `Released` and lets go of everything, as the older server does.
fn release(old: &mut Old, peer: &Peer) {
    peer.send(&Takeover::Released, &[]);
    old.exit();
}

/// A window attached to workspace `ws`.
fn window_on(server: &TestServer, ws: u64) -> common::TestClient {
    server.connect_with(ClientOptions {
        attach: AttachTo::Workspace(WorkspaceId(ws)),
        ..ClientOptions::default()
    })
}

fn ids(ids: &[u64]) -> Vec<CoreTerminalId> {
    ids.iter().copied().map(CoreTerminalId::from).collect()
}

/// What a plain window attaches to once every terminal was recovered: the one workspace, "Recovered"; its tabs'
/// terminals, after checking that the active tab's terminal shows its screen (`hello` and more) when `screens`.
fn recovered_tabs(c: &mut common::TestClient, screens: bool) -> Vec<Vec<u64>> {
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name.as_str(), "Recovered");
    c.wait_until("the workspace list", |c| c.workspaces.is_some());
    let list = c.workspaces.clone().expect("the workspace list");
    assert_eq!(list.len(), 1, "nothing else: {list:?}");
    if screens {
        let shown = leaves(&ws.tabs[ws.active_tab as usize])[0];
        c.wait_screen(shown, "hello");
    }
    ws.tabs.iter().map(leaves).collect()
}

/// Fallback step 1: the layout and the screens. Every workspace, tab and terminal keeps its id, each terminal is
/// built paused with its screen before `Ready`, and nothing is registered with the keeper again.
#[test]
fn step_1_restores_the_layout_with_screens_and_keeps_ids() {
    let mut old = Old::start();
    let mut new = start(&old, &[5, 6], |_, _| {});
    new.peer.expect_hello();
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS,
        &old.handed_fds(),
    );
    assert!(new.peer.ready(), "the layout was kept");
    assert_eq!(new.spawner.adopted(), ids(&[5, 6]));
    for t in [5, 6] {
        assert!(script(&new.spawner, t).is_paused(), "terminal {t} paused");
    }
    assert_eq!(new.keeper.calls(), [Call::TakeTerminals(old.pid())]);

    release(&mut old, &new.peer);
    let mut c = window_on(&new.server, 7);
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.id, WorkspaceId(7));
    assert_eq!(ws.name.as_str(), "work");
    assert_eq!(ws.tabs[0].id.0, 8);
    assert_eq!(leaves(&ws.tabs[0]), [5, 6]);
    c.wait_screen(5, "hello five");
    c.wait_screen(6, "hello six");
    let (ok, text) = new.keeper.result();
    assert!(ok, "{text}");
    let calls = new.keeper.calls();
    assert!(
        !calls
            .iter()
            .any(|c| matches!(c, Call::Register(_) | Call::TakeOrphans)),
        "{calls:?}"
    );
}

/// Fallback step 2: a layout the new build refuses (corrupt, or written by a newer format) puts every terminal in a
/// workspace named "Recovered", one tab each, with its screen; `Ready` says the layout was not kept.
#[test]
fn step_2_a_rejected_layout_puts_every_terminal_in_recovered_with_screens() {
    let newer = String::from_utf8(JsonLayoutCodec.encode(&layout(7)))
        .expect("json")
        .replacen("\"version\": 6", "\"version\": 99", 1);
    assert!(newer.contains("\"version\": 99"), "{newer}");
    for (what, bytes) in [
        ("corrupt", b"not a layout".to_vec()),
        ("newer", newer.into_bytes()),
    ] {
        let mut old = Old::start();
        let mut new = start(&old, &[5, 6], |_, _| {});
        new.peer.expect_hello();
        new.peer.hand_over(&bytes, &SCREENS, &old.handed_fds());
        assert!(!new.peer.ready(), "{what}: the layout was not kept");
        release(&mut old, &new.peer);
        let mut c = new.server.connect();
        assert_eq!(recovered_tabs(&mut c, true), [vec![5], vec![6]], "{what}");
        assert!(new.keeper.result().0, "{what}");
    }
}

/// Fallback step 3: an older server that speaks another version of the state part sends none, so the layout comes
/// from disk (saved there as the upgrade began), the screens start blank, and the new server binds its own
/// listeners once the older one has exited.
#[test]
fn step_3_a_version_mismatch_restores_from_disk_with_blank_screens() {
    let mut old = Old::start();
    JsonLayoutStore::new(old.state.path())
        .save(&layout(7))
        .expect("save");
    let mut new = start(&old, &[5, 6], |_, _| {});
    new.peer.expect_hello();
    new.peer.send(
        &Takeover::Refused {
            proto: TAKEOVER_PROTO + 1,
        },
        &[],
    );
    assert!(new.peer.ready(), "the layout from disk was kept");
    assert_eq!(new.spawner.adopted(), ids(&[5, 6]));
    assert!(script(&new.spawner, 5).is_paused());

    release(&mut old, &new.peer);
    // Its own listener is bound once the older server has exited; the keeper is told after.
    let (ok, text) = new.keeper.result();
    assert!(ok, "{text}");
    let mut c = window_on(&new.server, 7);
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(leaves(&ws.tabs[0]), [5, 6]);
    c.wait_update(5, |_| true);
    assert!(c.screen_text(5).trim().is_empty(), "{:?}", c.screen_text(5));
    script(&new.spawner, 5).output(b"redrawn");
    c.wait_screen(5, "redrawn");
}

/// Fallback step 3 with no layout on disk this build reads (a broken file, or a newer build's): every terminal in
/// "Recovered", and `Ready` says so.
#[test]
fn step_3_without_a_layout_on_disk_recovers_every_terminal() {
    for content in ["{ broken", r#"{"version":7,"workspaces":[]}"#] {
        let mut old = Old::start();
        std::fs::write(old.state.path().join("layouts.json"), content).expect("write");
        let mut new = start(&old, &[5, 6], |_, _| {});
        new.peer.expect_hello();
        new.peer.send(&Takeover::Refused { proto: 0 }, &[]);
        assert!(!new.peer.ready(), "nothing was kept: {content}");
        release(&mut old, &new.peer);
        let (ok, text) = new.keeper.result();
        assert!(ok, "{text}");
        let mut c = new.server.connect();
        assert_eq!(
            recovered_tabs(&mut c, false),
            [vec![5], vec![6]],
            "{content}"
        );
    }
}

/// Fallback step 4: a terminal the older server sent a screen for that the keeper does not hand over aborts the
/// takeover before `Ready`: the older server is told `Abort`, the keeper is told it failed, and the new server
/// ends without building anything.
#[test]
fn step_4_terminals_unobtainable_aborts_before_ready() {
    let old = Old::start();
    let mut new = start(&old, &[5], |_, _| {});
    new.peer.expect_hello();
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS,
        &old.handed_fds(),
    );
    let reason = new.peer.abort();
    assert!(reason.contains('6'), "{reason}");
    assert_eq!(new.server.wait_result().expect("served"), Served::Aborted);
    let (ok, text) = new.keeper.result();
    assert!(!ok);
    assert!(text.contains('6'), "{text}");
    assert!(
        !new.keeper
            .calls()
            .iter()
            .any(|c| matches!(c, Call::CanHandOver(_))),
        "a server that did not take over said what it can hand over"
    );
    assert_eq!(new.spawner.adopted(), ids(&[]));
    assert_eq!(new.peer.recv(), None, "the channel is closed");
}

/// A new server says the takeover version it speaks (`Upgrade::speaks`) in `Hello`, and takes a state part only at
/// that version: a `Welcome` at another is out of turn, and it aborts before taking anything.
#[test]
fn a_new_server_says_the_version_it_speaks_and_takes_no_state_part_at_another() {
    let old = Old::start();
    let mut new = start(&old, &[5], |_, upgrade| upgrade.speaks = TAKEOVER_PROTO + 1);
    assert_eq!(
        new.peer.recv(),
        Some(Takeover::Hello {
            proto: TAKEOVER_PROTO + 1
        })
    );
    new.peer.send(
        &Takeover::Welcome {
            proto: TAKEOVER_PROTO,
            build: witty_protocol::WireText::cut("old"),
        },
        &[],
    );
    let reason = new.peer.abort();
    assert!(reason.contains("Welcome"), "{reason}");
    assert_eq!(new.server.wait_result().expect("served"), Served::Aborted);
    assert_eq!(new.spawner.adopted(), ids(&[]));
}

/// Fallback step 4: a list of terminals the keeper did not end (it was slow, or went) may miss some, and with no
/// state part (step 3) no screen names them. The takeover aborts before `Ready`, so the older server keeps them;
/// going on would leave the missing ones to hang up when the older server exits.
#[test]
fn step_4_an_incomplete_list_of_terminals_aborts_before_ready() {
    let mut old = Old::start();
    JsonLayoutStore::new(old.state.path())
        .save(&layout(7))
        .expect("save");
    let mut new = start_keeping(&old, &[5], true, |_, _| {});
    new.peer.expect_hello();
    new.peer.send(
        &Takeover::Refused {
            proto: TAKEOVER_PROTO + 1,
        },
        &[],
    );
    let reason = new.peer.abort();
    assert!(reason.contains("incomplete"), "{reason}");
    assert_eq!(new.server.wait_result().expect("served"), Served::Aborted);
    let (ok, text) = new.keeper.result();
    assert!(!ok, "{text}");
    assert_eq!(new.spawner.adopted(), ids(&[]));
    old.exit();
}

/// Fallback step 4 too: a terminal that cannot be built aborts. Those already built stay paused, never dropped
/// (dropping one would hang its program up): the older server keeps them.
#[test]
fn a_terminal_that_cannot_be_built_aborts_before_ready() {
    let old = Old::start();
    let mut new = start(&old, &[5, 6], |_, _| {});
    new.spawner.refuse_adoption(CoreTerminalId::from(6));
    new.peer.expect_hello();
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS,
        &old.handed_fds(),
    );
    let reason = new.peer.abort();
    assert!(reason.contains('6'), "{reason}");
    assert_eq!(new.server.wait_result().expect("served"), Served::Aborted);
    assert!(!new.keeper.result().0);
    let five = script(&new.spawner, 5);
    assert!(
        five.is_paused(),
        "terminal 5 is still paused, its handle kept"
    );
}

/// Nothing is read before `Released`: what a program writes while both servers hold its terminal paused waits,
/// and appears on the new server's screen once, after `Released`.
#[test]
fn nothing_is_read_before_released() {
    let mut old = Old::start();
    let mut new = start(&old, &[5, 6], |_, _| {});
    new.peer.expect_hello();
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS,
        &old.handed_fds(),
    );
    assert!(new.peer.ready());
    let five = script(&new.spawner, 5);
    five.output(b" and more");
    assert!(five.is_paused(), "still paused");

    release(&mut old, &new.peer);
    let mut c = window_on(&new.server, 7);
    c.wait_screen(5, "hello five and more");
    assert!(!five.is_paused(), "resumed after Released");
    assert_eq!(c.screen_text(5).matches("and more").count(), 1);
}

/// The new server installs its shell integration scripts only once it holds the server: not before `Released`
/// (an upgrade that aborts leaves the older server's under its shells), and before the first fresh shell the restore
/// asked for starts, which runs with them.
#[test]
fn the_scripts_are_installed_after_released_and_before_any_shell_starts() {
    let mut old = Old::start();
    let scripts = tempfile::tempdir().expect("the scripts' folder");
    let installs = Arc::new(Mutex::new(0_usize));
    let mut new = start(&old, &[5], |_, upgrade| {
        let (dir, installs) = (
            scripts.path().join("shell-integration"),
            Arc::clone(&installs),
        );
        upgrade.install_integration = Box::new(move || {
            *installs.lock().expect("installs") += 1;
            Some(witty_pty::install_shell_integration(&dir).expect("install the scripts"))
        });
    });
    new.peer.expect_hello();
    // Terminal 6 ended before the upgrade: the keeper hands over 5 alone, and 6's leaf gets a fresh shell.
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS[..1],
        &old.handed_fds(),
    );
    assert!(new.peer.ready());
    assert_eq!(
        *installs.lock().expect("installs"),
        0,
        "installed before Released"
    );
    assert!(
        new.spawner.specs().is_empty(),
        "a shell started before Released"
    );

    release(&mut old, &new.peer);
    poll_until("the fresh shell", || !new.spawner.specs().is_empty());
    assert_eq!(*installs.lock().expect("installs"), 1);
    let want = scripts.path().join("shell-integration");
    for (t, spec) in new.spawner.specs() {
        let dir = spec
            .env
            .iter()
            .find(|(k, _)| k == "WITTY_SHELL_INTEGRATION_DIR")
            .map(|(_, v)| PathBuf::from(v));
        assert_eq!(
            dir.as_deref(),
            Some(want.as_path()),
            "terminal {t:?}'s shell"
        );
    }
    let (ok, text) = new.keeper.result();
    assert!(ok, "{text}");
}

/// A fresh shell the upgrade asks for that cannot start is in Recently closed, and the first window is told, once.
#[test]
fn the_first_window_is_told_of_a_terminal_that_could_not_start_after_an_upgrade() {
    let mut old = Old::start();
    let mut new = start(&old, &[5], |cfg, _| {
        cfg.settings.shell = vec!["no-such-shell".into()];
        cfg.settings.fallback_shells = Vec::new();
    });
    new.spawner.refuse("no-such-shell");
    new.peer.expect_hello();
    // Terminal 6 ended before the upgrade: its leaf gets a fresh shell, once released.
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS[..1],
        &old.handed_fds(),
    );
    assert!(new.peer.ready());
    release(&mut old, &new.peer);

    let mut first = window_on(&new.server, 7);
    first.wait_workspace(|w| !w.tabs.is_empty());
    first.sync();
    // Empty: a new workspace's shell could not start either.
    let mut later = new.server.connect_with(ClientOptions {
        attach: AttachTo::Overview,
        ..ClientOptions::default()
    });
    later.wait_overview(|_| true);
    later.sync();

    assert_eq!(
        first.notices,
        ["1 terminal could not start again and is in Recently Closed."]
    );
    assert_eq!(later.notices, Vec::<String>::new());
}

/// The new server accepts nothing before `Released`: a window that connects meanwhile waits in the socket's queue,
/// unanswered, and is welcomed on the listener the older server handed over once it says `Released`.
#[test]
fn released_starts_accepting_on_the_received_listener() {
    let mut old = Old::start();
    let mut new = start(&old, &[5, 6], |_, _| {});
    new.peer.expect_hello();
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS,
        &old.handed_fds(),
    );
    assert!(new.peer.ready());
    let early = witty_platform::connect_at(&old.sock).expect("queued");
    send_hello(&early);
    set_read_timeout(&early, Some(Duration::from_millis(300))).expect("timeout");
    let mut reader = FrameReader::new(&early);
    let unanswered = reader.read_msg::<ServerMsg>();
    assert!(
        matches!(&unanswered, Err(e) if e.kind() == ErrorKind::WouldBlock),
        "nobody answers before Released: {unanswered:?}"
    );

    release(&mut old, &new.peer);
    set_read_timeout(&early, Some(LIVENESS)).expect("timeout");
    match reader.read_msg::<ServerMsg>() {
        Ok(Some(ServerMsg::Welcome { .. })) => {}
        other => panic!("expected Welcome, got {other:?}"),
    }
    assert!(old.sock.exists(), "the socket file is the one handed over");
    let mut c = window_on(&new.server, 7);
    c.wait_screen(6, "hello six");
}

/// An upgrade's new server says nothing of handing itself over until it took over (it holds nothing to hand over
/// before), then says it can, holding what the older server handed it: the listeners, the locks and the hook
/// socket.
#[test]
fn a_new_server_says_it_can_hand_over_once_it_took_over() {
    let mut old = Old::start();
    let consent = old.state.path().to_path_buf();
    let mut new = start(&old, &[5, 6], |cfg, _| {
        // Its hook socket comes later, from the older server, as a keeper-started server's does.
        cfg.agents = witty_agents::AgentHost::start(
            Vec::new(),
            Box::new(witty_persist::JsonConsentStore::new(&consent)),
            None,
            Arc::new(cfg.inbox.agent_events()),
            Box::new(witty_agents::SystemProcesses::default()),
            witty_agents::AgentHostConfig::default(),
            witty_agents::HostMessaging::off(),
        )
        .expect("the agent host");
    });
    new.peer.expect_hello();
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS,
        &old.handed_fds(),
    );
    assert!(new.peer.ready());
    assert!(
        !new.keeper
            .calls()
            .iter()
            .any(|c| matches!(c, Call::CanHandOver(_))),
        "said before it took over"
    );
    release(&mut old, &new.peer);
    let (ok, text) = new.keeper.result();
    assert!(ok, "{text}");
    let said: Vec<_> = new
        .keeper
        .calls()
        .into_iter()
        .filter(|c| matches!(c, Call::CanHandOver(_) | Call::Result(_)))
        .collect();
    assert_eq!(said, [Call::CanHandOver(true), Call::Result(true)]);
}

/// The older server gone after `Ready` without a word (it exited before sending `Released`) counts as released:
/// it let go of everything by exiting.
#[test]
fn an_older_server_that_exits_after_ready_without_released_counts_as_released() {
    let mut old = Old::start();
    let mut new = start(&old, &[5, 6], |_, _| {});
    new.peer.expect_hello();
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS,
        &old.handed_fds(),
    );
    assert!(new.peer.ready());
    old.exit();
    drop(new.peer.stream.shutdown(std::net::Shutdown::Both));
    let mut c = window_on(&new.server, 7);
    c.wait_screen(5, "hello five");
    assert!(new.keeper.result().0);
}

/// An older server that was stopped says `Abort` as it goes: the new one, though it said `Ready` and the older
/// process is gone, does not take over, so no server runs on after the stop (#671).
#[test]
fn an_older_server_that_says_abort_after_ready_is_not_taken_over_from() {
    let mut old = Old::start();
    let mut new = start(&old, &[5, 6], |_, _| {});
    new.peer.expect_hello();
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS,
        &old.handed_fds(),
    );
    assert!(new.peer.ready());
    old.exit();
    new.peer.abort_and_close("asked to stop");
    assert_eq!(new.server.wait_result().expect("served"), Served::Aborted);
    let (ok, text) = new.keeper.result();
    assert!(!ok, "{text}");
    assert!(text.contains("asked to stop"), "{text}");
}

/// The older server's `Abort` ends the takeover wherever it comes: in answer to `Hello`, in the middle of the state
/// part, and after it, before `Ready`. (There `Ready` may be what fails, on the closed channel, so its reason is not
/// looked for.)
#[test]
fn an_abort_from_the_older_server_ends_the_takeover_at_each_stage_before_ready() {
    for stage in ["hello", "state", "ready"] {
        let old = Old::start();
        let mut new = start(&old, &[5, 6], |_, _| {});
        new.peer.expect_hello();
        match stage {
            "hello" => {}
            "state" => new.peer.send(
                &Takeover::Welcome {
                    proto: TAKEOVER_PROTO,
                    build: witty_protocol::WireText::cut("old"),
                },
                &[],
            ),
            _ => new.peer.hand_over(
                &JsonLayoutCodec.encode(&layout(7)),
                &SCREENS,
                &old.handed_fds(),
            ),
        }
        new.peer.abort_and_close("asked to stop");
        assert_eq!(
            new.server.wait_result().expect("served"),
            Served::Aborted,
            "{stage}"
        );
        let (ok, text) = new.keeper.result();
        assert!(!ok, "{stage}: {text}");
        if stage != "ready" {
            assert!(text.contains("asked to stop"), "{stage}: {text}");
        }
    }
}

/// A saved workspace whose id the new model does not keep gets a new one: the older windows' ids are then not all
/// valid here, so `Ready` says the layout was not kept. Two cases a layout from another build can bring: an id the
/// format drops (0 is never issued), and an id repeated (the second workspace gets a new one).
#[test]
fn a_layout_whose_workspace_ids_are_not_all_kept_is_not_kept() {
    let mut repeated = layout(7);
    let mut second = repeated.workspaces[0].clone();
    second.name = "again".into();
    second.tabs[0].id = Some(TabId::from(9));
    *second.tabs[0].tree_mut().unwrap() = SavedPane::Leaf(saved(10));
    repeated.workspaces.push(second);
    for (what, saved_layout) in [("id 0", layout(0)), ("a repeated id", repeated)] {
        let old = Old::start();
        let mut new = start(&old, &[5, 6], |_, _| {});
        new.peer.expect_hello();
        new.peer.hand_over(
            &JsonLayoutCodec.encode(&saved_layout),
            &SCREENS,
            &old.handed_fds(),
        );
        assert!(!new.peer.ready(), "{what}");
    }
}

/// A stop asked while the takeover runs (`SIGTERM`) aborts it: the older server is told `Abort` and keeps serving.
#[test]
fn a_stop_during_the_takeover_aborts_it() {
    let old = Old::start();
    let New {
        server,
        mut peer,
        keeper,
        ..
    } = start(&old, &[5, 6], |_, _| {});
    peer.expect_hello();
    drop(server);
    let reason = peer.abort();
    assert!(
        reason.contains("the new server was asked to stop"),
        "{reason}"
    );
    assert!(!keeper.result().0);
}

/// A stop asked once the older server said `Released` (`SIGTERM` while the new server binds its own listeners) is
/// kept until listening starts: the takeover still completes (the keeper hears it worked), then the server stops as
/// any server does, every terminal ended, and the router ends clean. The older server has let go of everything by
/// then, so giving up instead would leave the terminals to a crash's recovery.
#[test]
fn a_stop_after_released_stops_the_server_once_it_listens() {
    // Short, so that a router still awaiting `Released` gives up within the test's wait (see below), and long enough
    // that the exchange before the bind fits in it on a loaded machine (it counts from the server's start).
    const WAIT: Duration = Duration::from_secs(2);
    let mut old = Old::start();
    JsonLayoutStore::new(old.state.path())
        .save(&layout(7))
        .expect("save");
    let (entered_tx, entered) = unbounded::<()>();
    let (go_tx, go) = unbounded::<()>();
    let mut new = start(&old, &[5, 6], |cfg, upgrade| {
        cfg.intervals.takeover_wait = WAIT;
        let bind = old.bind_own();
        upgrade.bind_own = Box::new(move || {
            let _ = entered_tx.send(());
            go.recv_timeout(LIVENESS)
                .map_err(|e| format!("the test never let the bind go on: {e}"))?;
            bind()
        });
    });
    new.peer.expect_hello();
    new.peer.send(
        &Takeover::Refused {
            proto: TAKEOVER_PROTO + 1,
        },
        &[],
    );
    assert!(new.peer.ready());
    release(&mut old, &new.peer);
    entered
        .recv_timeout(LIVENESS)
        .expect("the new server binds its own listeners");
    // `Released` was reported before the bind began; past the bound a router still awaiting it would have given up,
    // so no result by then shows the router is in `Binding`.
    std::thread::sleep(WAIT * 2);
    assert!(
        !new.keeper
            .calls()
            .iter()
            .any(|c| matches!(c, Call::Result(_))),
        "the takeover ended before the bind: {:?}",
        new.keeper.calls()
    );

    new.server.stop();
    go_tx.send(()).expect("the bind waits");
    assert_eq!(new.server.wait_result().expect("served"), Served::Stopped);
    let calls = new.keeper.calls();
    let worked = calls
        .iter()
        .position(|c| *c == Call::Result(true))
        .unwrap_or_else(|| panic!("the takeover did not complete: {calls:?}"));
    for t in [5, 6] {
        let closed = calls
            .iter()
            .position(|c| *c == Call::Close(t))
            .unwrap_or_else(|| panic!("terminal {t} was not ended: {calls:?}"));
        assert!(
            closed > worked,
            "terminal {t} ended before the result: {calls:?}"
        );
    }
    assert!(!calls.contains(&Call::Result(false)), "{calls:?}");
}

/// The state part that does not come within its bound (`takeover_wait`) is an abort (#512): the older server, which
/// said `Welcome` and then nothing, reads `Abort`, and the keeper hears the takeover failed.
#[test]
fn a_new_server_gives_up_when_the_state_part_does_not_come_within_its_bound() {
    let old = Old::start();
    // The bound counts from the server's start, not from `Welcome`, and the wait for the new server's word is well
    // past it, short of the default bound (10 s) a router that ignored the configured one would use.
    let mut new = start(&old, &[5, 6], |cfg, _| {
        cfg.intervals.takeover_wait = Duration::from_secs(1);
    });
    new.peer.expect_hello();
    // On a loaded machine the bound can pass before `Welcome` is sent, and the new server has then shut the channel
    // down: the send fails, and the `Abort` it sent first is still there to read.
    let _ = new.peer.try_send(
        &Takeover::Welcome {
            proto: TAKEOVER_PROTO,
            build: witty_protocol::WireText::cut("old"),
        },
        &[],
    );
    assert!(
        wait_readable(&new.peer.stream, Some(Duration::from_secs(5))).expect("wait"),
        "no word from the new server within 5 s"
    );
    let reason = new.peer.abort();
    assert!(reason.contains("did not answer"), "{reason}");
    assert_eq!(new.server.wait_result().expect("served"), Served::Aborted);
    assert!(!new.keeper.result().0);
}

/// A stop once the new server gave the go-ahead for `Ready` (said or not yet) sends no `Abort`, which the older server
/// would no longer read, but it shuts the channel down: the older server's read ends at once, not at its own bound
/// (`takeover_wait`, 10 s here).
#[test]
fn a_stop_after_the_go_ahead_for_ready_closes_the_channel_at_once() {
    let old = Old::start();
    let mut new = start(&old, &[5, 6], |cfg, _| {
        cfg.intervals.takeover_wait = Duration::from_secs(10);
    });
    new.peer.expect_hello();
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout(7)),
        &SCREENS,
        &old.handed_fds(),
    );
    // `Ready` is written, so the go-ahead was given.
    assert!(wait_readable(&new.peer.stream, Some(LIVENESS)).expect("wait"));
    new.server.stop();
    let stopped = Instant::now();
    let mut said = Vec::new();
    loop {
        let left = Duration::from_secs(1).saturating_sub(stopped.elapsed());
        assert!(
            wait_readable(&new.peer.stream, Some(left)).expect("wait"),
            "the channel still open 1 s after the stop; read {said:?}"
        );
        match new.peer.recv() {
            None => break,
            Some(msg @ Takeover::Ready { .. }) if said.is_empty() => said.push(msg),
            Some(other) => panic!("the new server said {other:?} after {said:?}"),
        }
    }
    assert_eq!(new.server.wait_result().expect("served"), Served::Aborted);
    assert!(!new.keeper.result().0);
}

/// With `takeover-faults` the composition root injects an abort at a stage (`WITTY_TAKEOVER_FAIL`): at each before
/// `Released`, the older server is told `Abort`, the keeper that it failed, and the terminals built so far stay
/// paused. At `Ready` it is the takeover thread that says `Abort`, where it would have said `Ready`.
#[test]
fn an_abort_injected_at_each_stage_tells_the_old_server() {
    for stage in TakeoverStage::ALL
        .into_iter()
        .take_while(|s| *s != TakeoverStage::Released)
    {
        let old = Old::start();
        let mut new = start(&old, &[5, 6], |_, upgrade| upgrade.fail_at = Some(stage));
        if stage != TakeoverStage::Hello {
            new.peer.expect_hello();
            new.peer.hand_over(
                &JsonLayoutCodec.encode(&layout(7)),
                &SCREENS,
                &old.handed_fds(),
            );
        }
        let reason = new.peer.abort();
        assert!(reason.contains(stage.name()), "{stage:?}: {reason}");
        assert_eq!(
            new.server.wait_result().expect("served"),
            Served::Aborted,
            "{stage:?}"
        );
        assert!(!new.keeper.result().0, "{stage:?}");
        for t in new.spawner.adopted() {
            assert!(
                script(&new.spawner, t.get()).is_paused(),
                "{stage:?}: terminal {t:?} kept paused"
            );
        }
    }
}

/// Workspaces 1 and 2, which windows showed when the layout was saved, and 3, which none did: one tab each, on
/// terminals 5, 6 and 7.
fn layout_shown() -> SavedLayout {
    let workspace = |id: u64, t: u64, shown: bool| SavedWorkspace {
        id: Some(CoreWorkspaceId::from(id)),
        name: format!("work {id}"),
        renamed: true,
        directory: None,
        repo: None,
        tabs: vec![SavedTab {
            layers: Vec::new(),
            id: Some(TabId::from(10 + id)),
            content: witty_core::TabContent::Terminals {
                layout: SavedPane::Leaf(saved(t)),
                focused: 0,
            },
            custom_title: None,
        }],
        active_tab: 0,
        scratch: None,
        shown,
    };
    SavedLayout {
        workspaces: vec![
            workspace(1, 5, true),
            workspace(2, 6, true),
            workspace(3, 7, false),
        ],
    }
}

const SHOWN_SCREENS: [(u64, &[u8]); 3] =
    [(5, b"hello five"), (6, b"hello six"), (7, b"hello seven")];

/// A new server that took over [`layout_shown`] from `old` as fallback step 1, `tweak` changing its configuration;
/// it listens. Also the moment just before `Released` was said: listening starts after it.
fn taken_over_shown(old: &mut Old, tweak: impl FnOnce(&mut ServerConfig)) -> (New, Instant) {
    let mut new = start(old, &[5, 6, 7], |cfg, _| tweak(cfg));
    new.peer.expect_hello();
    new.peer.hand_over(
        &JsonLayoutCodec.encode(&layout_shown()),
        &SHOWN_SCREENS,
        &old.handed_fds(),
    );
    assert!(new.peer.ready(), "the layout was kept");
    let released = Instant::now();
    release(old, &new.peer);
    let (ok, text) = new.keeper.result();
    assert!(ok, "{text}");
    (new, released)
}

/// Reads `c` for `wait`: no workspace view comes meanwhile, and the connection stays open.
fn no_view_for(c: &mut common::TestClient, wait: Duration) {
    let end = Instant::now() + wait;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        if c.next(left).is_none() {
            break;
        }
    }
    assert!(c.workspace.is_none(), "a view came: {:?}", c.workspace);
    assert!(!c.eof, "the connection closed");
}

/// After an upgrade that kept the layout, a plain attach that comes before the relaunched windows waits for them,
/// so it cannot take a workspace one of them comes back to; once the last has come, it gets the workspace no window
/// showed.
#[test]
fn a_default_attach_waits_for_the_relaunched_windows_then_runs() {
    let mut old = Old::start();
    let (new, _) = taken_over_shown(&mut old, |_| {});
    let mut plain = new.server.connect();
    no_view_for(&mut plain, Duration::from_millis(300));
    // What the waiting window sends waits behind its attach, and is handled after it.
    plain.send(&ClientMsg::Sync { id: 99 });
    let mut one = window_on(&new.server, 1);
    assert_eq!(
        one.wait_workspace(|w| !w.tabs.is_empty()).id,
        WorkspaceId(1)
    );
    no_view_for(&mut plain, Duration::from_millis(300));
    assert!(plain.synced.is_empty(), "{:?}", plain.synced);
    let mut two = window_on(&new.server, 2);
    assert_eq!(
        two.wait_workspace(|w| !w.tabs.is_empty()).id,
        WorkspaceId(2)
    );
    let ws = plain.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.id, WorkspaceId(3));
    assert_eq!(leaves(&ws.tabs[0]), [7]);
    plain.wait_until("the held Sync answered", |c| c.synced == [99]);
}

/// The wait is bounded: when a relaunched window never comes (its relaunch failed), the plain attach gets no view
/// until `reattach_wait` after listening started, then opens as an Overview window and is asked to show the
/// Overview; the workspace that window showed stays detached for it.
#[test]
fn a_default_attach_waits_at_most_the_reattach_bound_then_gets_the_overview() {
    const BOUND: Duration = Duration::from_millis(300);
    let mut old = Old::start();
    let (new, released) = taken_over_shown(&mut old, |cfg| cfg.intervals.reattach_wait = BOUND);
    let mut one = window_on(&new.server, 1);
    one.wait_workspace(|w| !w.tabs.is_empty());
    let mut plain = new.server.connect();
    let asked = plain.wait_for("the Overview asked for", |_, m| {
        matches!(m, ServerMsg::OverviewRequest(OverviewRequest::Show))
    });
    assert!(
        asked.at >= released + BOUND,
        "asked {:?} after Released, before the bound",
        asked.at - released
    );
    assert!(plain.workspace.is_none(), "a view came before the bound");
    plain.wait_overview(|_| true);
    plain.sync();
    assert!(plain.workspace.is_none(), "{:?}", plain.workspace);
    one.sync();
    let list = one.workspaces.clone().expect("the workspace list");
    let two = list.iter().find(|s| s.id == WorkspaceId(2));
    assert!(two.is_some_and(|s| !s.shown), "{list:?}");
    let mut late = window_on(&new.server, 2);
    assert_eq!(
        late.wait_workspace(|w| !w.tabs.is_empty()).id,
        WorkspaceId(2)
    );
}

/// Only a plain attach can take a workspace a relaunched window comes back to: a new workspace, and an Overview
/// window, never wait.
#[test]
fn a_new_workspace_attach_never_waits() {
    let mut old = Old::start();
    let (new, _) = taken_over_shown(&mut old, |_| {});
    let mut fresh = new.server.connect_with(ClientOptions {
        attach: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        ..ClientOptions::default()
    });
    let ws = fresh.wait_workspace(|w| !w.tabs.is_empty());
    assert!(![1, 2, 3].contains(&ws.id.0), "{:?}", ws.id);
    let mut overview = new.server.connect_with(ClientOptions {
        attach: AttachTo::Overview,
        ..ClientOptions::default()
    });
    overview.wait_overview(|_| true);
}

/// Without the layout kept (fallback step 2, here a layout whose workspaces windows showed, written by a newer
/// format), no window comes back to a workspace: a plain attach gets "Recovered" at once.
#[test]
fn without_the_layout_kept_nothing_waits() {
    let newer = String::from_utf8(JsonLayoutCodec.encode(&layout_shown()))
        .expect("json")
        .replacen("\"version\": 6", "\"version\": 99", 1);
    assert!(newer.contains("\"version\": 99"), "{newer}");
    let mut old = Old::start();
    let mut new = start(&old, &[5, 6, 7], |_, _| {});
    new.peer.expect_hello();
    new.peer
        .hand_over(newer.as_bytes(), &SHOWN_SCREENS, &old.handed_fds());
    assert!(!new.peer.ready(), "the layout was not kept");
    release(&mut old, &new.peer);
    assert!(new.keeper.result().0);
    let mut c = new.server.connect();
    assert_eq!(recovered_tabs(&mut c, true), [vec![5], vec![6], vec![7]]);
}

/// A plain start restoring a layout whose workspaces windows showed holds no attach: no window of an older server
/// relaunches into it.
#[test]
fn a_plain_start_holds_no_attach() {
    let state = tempfile::tempdir().expect("state dir");
    JsonLayoutStore::new(state.path())
        .save(&layout_shown())
        .expect("save");
    let (server, _spawner) = TestServer::scripted_in(state.path(), |_| {});
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert!(
        [1, 2, 3].contains(&ws.id.0),
        "a restored workspace: {:?}",
        ws.id
    );
}

#[path = "upgrade_new/messages.rs"]
mod messages;
/// Real PTYs: the older server's terminal is a real program on a real PTY, its reader paused as the older server
/// pauses it; the keeper hands the new server copies of its master and pidfd.
#[path = "upgrade_new/real_pty.rs"]
mod real_pty;
