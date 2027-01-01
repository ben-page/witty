//! Scrolls and resizes that wait for their terminal as an upgrade begins (ADR-0055): the screens are sent without what
//! they would do, and they are done after an abort.

use super::*;
use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use witty_protocol::{FrameReader, Pos, PosRange, TerminalId};
use witty_term::TermState;
use witty_term::ports::{
    AdoptSpec, PtyError, SharedTerm, SpawnSpec, TermGuard, TerminalIo, TerminalSink,
    TerminalSpawner,
};

fn resize(t: u64, (cols, rows): (u16, u16)) -> ClientMsg {
    ClientMsg::Resize {
        term: TerminalId::from(t),
        cols,
        rows,
        cell_px: None,
    }
}

fn size(state: &SharedTerm) -> (u16, u16) {
    state.with(|s| s.size())
}

fn offset(state: &SharedTerm) -> u32 {
    state.with(|s| s.viewport_offset())
}

/// The size of every terminal here until a resize is done.
const OLD: (u16, u16) = (80, 24);

/// A window with two tabs, of terminals `t1` and `t2`. With `t1` locked, its session has waiting: a resize of `t1` to
/// 101x31, a scroll of `t2` to 5 rows back and a `Sync` of id 1.
struct Waiting {
    older: Older,
    c: TestClient,
    /// Another window, with nothing waiting.
    other: TestClient,
    t1: (u64, SharedTerm),
    t2: (u64, SharedTerm),
}

impl Waiting {
    fn new() -> Self {
        Self::on(Older::start(LIVENESS))
    }

    fn on(older: Older) -> Self {
        let mut c = older.server.connect();
        let (t1, _) = first_terminal(&mut c);
        c.send(&ClientMsg::NewTab { cwd_from: None });
        let t2 = leaves(&c.wait_workspace(|w| w.tabs.len() == 2).tabs[1])[0];
        let lines: Vec<u8> = (0..60)
            .flat_map(|n| format!("line {n}\r\n").into_bytes())
            .collect();
        script(&older.spawner, t2).output(&lines);
        let other = overview_window(&older.server);
        let state = |t| script(&older.spawner, t).shared();
        let (t1, t2) = ((t1, state(t1)), (t2, state(t2)));
        Self {
            older,
            c,
            other,
            t1,
            t2,
        }
    }

    /// Has the ops and the `Sync` waiting in the session, `t1` being locked by the caller.
    fn send_ops(&mut self) {
        self.c.send(&resize(self.t1.0, (101, 31)));
        self.c.send(&ClientMsg::ScrollToOffset {
            term: TerminalId::from(self.t2.0),
            offset: 5,
        });
        self.c.send(&ClientMsg::Sync { id: 1 });
        let first = self.c.workspace.as_ref().expect("a workspace").tabs[0].id;
        self.c.send(&ClientMsg::SelectTab { tab: first });
        // The view comes after the ops, so its session has them.
        self.c.wait_workspace(|w| w.active_tab == 0);
    }

    /// Has the ops wait, then the upgrade begin, and lets go of `t1` once everything is paused: the new server's end,
    /// with the state part read.
    fn upgrade(&mut self) -> (Peer, State) {
        let t1 = self.t1.1.clone();
        let guard = lock(&t1);
        self.send_ops();
        let mut peer = self.older.request();
        upgrading(&mut self.c);
        // Answered after the turn that paused.
        self.other.sync();
        drop(guard);
        let state = peer.take_state();
        (peer, state)
    }
}

fn lock(state: &SharedTerm) -> TermGuard<'_> {
    state.try_lock_for(LIVENESS).expect("the terminal is free")
}

/// Nothing is done once the screens are read. After the abort the ops that waited are done first, in order, then the one
/// the router held meanwhile, each `Synced` behind its own.
#[test]
fn an_op_waiting_at_an_upgrade_runs_after_an_abort() {
    let mut w = Waiting::new();
    let (peer, state) = w.upgrade();
    w.c.send(&resize(w.t1.0, (102, 32)));
    w.c.send(&ClientMsg::Sync { id: 2 });
    unanswered(&mut w.c, "Synced", |m| {
        matches!(m, ServerMsg::Synced { .. })
    });
    let during = (size(&w.t1.1), offset(&w.t2.1));
    let screen = w.t1.1.with(|s| s.state_as_vt());

    // The scroll waits for its terminal, and with it all behind it, so what came before is seen alone.
    let guard = lock(&w.t2.1);
    abort(&peer);
    let _ = aborted(&mut w.c);
    let first = (size(&w.t1.1), w.c.synced.clone());
    drop(guard);
    w.c.wait_for("Synced 1", |_, m| matches!(m, ServerMsg::Synced { id: 1 }));
    let scrolled = offset(&w.t2.1);
    w.c.wait_for("Synced 2", |_, m| matches!(m, ServerMsg::Synced { id: 2 }));

    assert_eq!(during, (OLD, 0), "done during the upgrade");
    assert_eq!(state.screens[&w.t1.0], screen, "the screen sent is stale");
    assert_eq!(first, ((101, 31), vec![]), "the op that waited");
    assert_eq!(scrolled, 5);
    assert_eq!(size(&w.t1.1), (102, 32), "the op held by the router");
}

/// The ops go with their window, which relaunches and sends its size to the new server; the `Synced` it was owed comes
/// before its last message.
#[test]
fn an_op_waiting_at_an_upgrade_goes_with_its_success() {
    let mut w = Waiting::new();
    let (mut peer, _state) = w.upgrade();
    peer.send(&Takeover::Ready { kept_layout: true });

    let _ = relaunch(&mut w.c);
    let _ = relaunch(&mut w.other);
    assert_eq!(peer.recv_msg(), Takeover::Released);
    let served = w.older.server.wait_result().expect("served");
    assert_eq!(served, Served::HandedOver);
    assert_eq!(w.c.synced.last(), Some(&1), "owed before the relaunch");
    assert_eq!((size(&w.t1.1), offset(&w.t2.1)), (OLD, 0));
}

/// What the terminals of [`RepliesAtThePause`] tell the test, and what they wait for.
#[derive(Clone)]
struct Signals {
    /// The router looked at a writer that holds input: it does after it has paused everything.
    looked: Sender<()>,
    /// The router resumes a terminal.
    resuming: Sender<()>,
    /// A resume, and the router with it, waits until the other end is dropped.
    go_on: Receiver<()>,
}

/// Terminals whose emulator queues a reply as its reader parks, which the program does not read while paused.
struct RepliesAtThePause {
    inner: Arc<dyn TerminalSpawner>,
    signals: Signals,
}

impl RepliesAtThePause {
    fn wrap(&self, inner: Box<dyn TerminalIo>) -> Box<dyn TerminalIo> {
        Box::new(RepliesIo {
            inner,
            signals: self.signals.clone(),
        })
    }
}

impl TerminalSpawner for RepliesAtThePause {
    fn spawn(
        &self,
        id: witty_core::TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        Ok(self.wrap(self.inner.spawn(id, spec, sink)?))
    }

    fn adopt(
        &self,
        id: witty_core::TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        Ok(self.wrap(self.inner.adopt(id, spec, sink)?))
    }
}

struct RepliesIo {
    inner: Box<dyn TerminalIo>,
    signals: Signals,
}

impl TerminalIo for RepliesIo {
    fn shared(&self) -> &SharedTerm {
        self.inner.shared()
    }
    fn write(&self, bytes: Vec<u8>) {
        self.inner.write(bytes);
    }
    fn resize(&self, state: &mut TermState, cols: u16, rows: u16) -> Result<(), PtyError> {
        self.inner.resize(state, cols, rows)
    }
    fn foreground_is_shell(&self) -> bool {
        self.inner.foreground_is_shell()
    }
    fn foreground_pid(&self) -> Option<u32> {
        self.inner.foreground_pid()
    }
    fn foreground_command(
        &self,
        pid: u32,
        wanted: &dyn Fn(&str) -> bool,
    ) -> Option<witty_core::ForegroundCommand> {
        self.inner.foreground_command(pid, wanted)
    }
    fn shell_pid(&self) -> u32 {
        self.inner.shell_pid()
    }
    fn cwd(&self) -> Option<String> {
        self.inner.cwd()
    }
    fn begin_pause(&self) {
        self.inner.write(b"reply".to_vec());
        self.inner.begin_pause();
    }
    fn await_pause(&self, deadline: Instant) -> Result<(), PtyError> {
        self.inner.await_pause(deadline)
    }
    fn resume(&self) {
        let _ = self.signals.resuming.send(());
        let _ = self.signals.go_on.recv();
        self.inner.resume();
    }
    fn input_waiting(&self) -> bool {
        let waiting = self.inner.input_waiting();
        if waiting {
            let _ = self.signals.looked.send(());
        }
        waiting
    }
    fn kill(&self) {
        self.inner.kill();
    }
    fn keeper_fds(&self) -> std::io::Result<(OwnedFd, OwnedFd)> {
        self.inner.keeper_fds()
    }
}

/// The upgrade fails between the pause and the takeover thread: a reply queued as a reader parked is still not written at
/// the writers' deadline. No window is told before the terminals resume, so what tells one finds its ops free to run, and
/// they are done.
#[test]
fn a_writer_still_waiting_after_the_pause_lets_the_ops_run() {
    let (looked_tx, looked) = unbounded();
    let (resuming_tx, resuming) = unbounded();
    let (go_on, go_on_rx) = bounded(0);
    let older = Older::start_with(LIVENESS, |cfg| {
        cfg.spawner = Arc::new(RepliesAtThePause {
            inner: Arc::clone(&cfg.spawner),
            signals: Signals {
                looked: looked_tx,
                resuming: resuming_tx,
                go_on: go_on_rx,
            },
        });
    });
    let mut w = Waiting::on(older);
    // Dropped before the server if the test fails, so the router can end.
    let go_on = go_on;
    for t in [w.t1.0, w.t2.0] {
        script(&w.older.spawner, t).read_input_only_while_unpaused();
    }
    let t1 = w.t1.1.clone();
    let guard = lock(&t1);
    w.send_ops();
    let mut peer = w.older.request();
    // The wait after the pause looks: nothing waited before it. From here on the ops are held.
    let paused = looked.recv_timeout(LIVENESS);
    drop(guard);
    let resumes = resuming.recv_timeout(LIVENESS);
    for c in [&mut w.c, &mut w.other] {
        unanswered(c, "UpgradeAborted", |m| {
            matches!(m, ServerMsg::UpgradeAborted { .. })
        });
    }
    drop(go_on);
    let told = [aborted(&mut w.c), aborted(&mut w.other)];
    w.c.wait_until("Synced 1", |c| c.synced == [1]);

    assert_eq!(paused, Ok(()), "no writer waited after the pause");
    assert_eq!(resumes, Ok(()), "nothing was resumed");
    for text in &told {
        assert!(text.contains("has input it has not read"), "{text}");
    }
    refused(&mut peer, &told[0]);
    assert_eq!((size(&w.t1.1), offset(&w.t2.1)), ((101, 31), 5));
}

/// A failure after the saver and the operations were held. The blocked resume
/// lets the test release the lock before the abort can wake the session.
#[test]
fn a_takeover_thread_that_cannot_start_resumes_before_telling_the_windows() {
    let (resuming, resumes) = unbounded();
    let (go_on, wait) = bounded(0);
    let older = Older::start_with(LIVENESS, |cfg| {
        cfg.fail_takeover_spawn = true;
        cfg.spawner = Arc::new(RepliesAtThePause {
            inner: Arc::clone(&cfg.spawner),
            signals: Signals {
                looked: unbounded().0,
                resuming,
                go_on: wait,
            },
        });
    });
    let mut w = Waiting::on(older);
    // Dropped before the server on failure.
    let go_on = go_on;
    let t1 = w.t1.1.clone();
    let guard = lock(&t1);
    w.send_ops();
    let mut peer = w.older.request();
    resumes.recv_timeout(LIVENESS).expect("a resume");
    drop(guard);
    for c in [&mut w.c, &mut w.other] {
        unanswered(c, "UpgradeAborted", |m| {
            matches!(m, ServerMsg::UpgradeAborted { .. })
        });
    }
    drop(go_on);
    for c in [&mut w.c, &mut w.other] {
        let text = aborted(c);
        assert!(text.contains("the takeover thread did not start"), "{text}");
    }
    assert!(peer.aborted().contains("the takeover thread did not start"));
    w.c.wait_until("Synced 1", |c| c.synced == [1]);
    assert_eq!((size(&w.t1.1), offset(&w.t2.1)), ((101, 31), 5));
    for t in [w.t1.0, w.t2.0] {
        assert!(!script(&w.older.spawner, t).is_paused());
    }
    w.c.send(&ClientMsg::NewTab { cwd_from: None });
    w.c.wait_workspace(|ws| ws.tabs.len() == 3);
    let disk = JsonLayoutStore::new(w.older.state.path());
    poll_until("the saver resumed", || {
        disk.load()
            .expect("on disk")
            .workspaces
            .iter()
            .any(|ws| ws.tabs.len() == 3)
    });

    let mut second = w.older.request();
    assert_eq!(second.take_state().screens.len(), 3);
    abort(&second);
    let _ = aborted(&mut w.c);
}

/// The body length of the next frame the server wrote to `window`; its body is not read.
fn frame(window: &mut UnixStream) -> usize {
    let mut len = [0; 4];
    window.read_exact(&mut len).expect("a frame");
    u32::from_le_bytes(len).try_into().expect("a length")
}

/// A window on a workspace of its own that stopped reading in the middle of an answer too long for its socket: its
/// session is stuck in that write. Returned with its terminal.
fn hung_window(older: &Older) -> (UnixStream, u64) {
    /// Their text is some 640 kB, more than the socket holds.
    const LINES: usize = 8000;
    let mut window = UnixStream::connect(&older.server.sock).expect("connect");
    window.set_read_timeout(Some(LIVENESS)).expect("timeout");
    let attach = ClientMsg::Attach {
        to: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        launch: None,
        env: Box::default(),
    };
    for msg in [common::hello(), attach] {
        write_msg(&mut window, &msg).expect("send");
    }
    let skip = |window: &mut UnixStream, len: usize| {
        window.read_exact(&mut vec![0; len]).expect("a body");
    };
    // The terminal has started by its first view, so there is a frame to read until then.
    let started = || {
        let id = older.spawner.specs().first()?.0;
        older.spawner.terminal(id).map(|_| id.get())
    };
    let t = loop {
        if let Some(t) = started() {
            break t;
        }
        let len = frame(&mut window);
        skip(&mut window, len);
    };
    script(&older.spawner, t).output(&[&[b'x'; 79][..], b"\r\n"].concat().repeat(LINES));
    // From the oldest row to the last, as the view that shows the last line gives them.
    let mut starts: Vec<Pos> = Vec::new();
    let range = loop {
        let len = frame(&mut window);
        let mut framed = u32::try_from(len).expect("short").to_le_bytes().to_vec();
        framed.resize(4 + len, 0);
        window.read_exact(&mut framed[4..]).expect("a body");
        let msg = FrameReader::new(&framed[..]).read_msg().expect("a message");
        let Some(ServerMsg::TermUpdate(u)) = msg else {
            continue;
        };
        starts = u.row_starts.unwrap_or(starts);
        if u.history as usize + usize::from(u.rows) > LINES {
            break PosRange::new(u.oldest, *starts.last().expect("a row"));
        }
    };
    let all = ClientMsg::SelectRange {
        term: TerminalId::from(t),
        range,
        block: false,
    };
    write_msg(&mut window, &all).expect("send");
    loop {
        match frame(&mut window) {
            len if len > 79 * LINES => return (window, t),
            len => skip(&mut window, len),
        }
    }
}

/// The op of a window whose session is stuck in a write is never done. The upgrade holds it and does not wait for it.
#[test]
fn an_upgrade_does_not_wait_for_a_hung_window() {
    let older = Older::start(LIVENESS);
    let (mut hung, t) = hung_window(&older);
    let mut other = overview_window(&older.server);
    write_msg(&mut hung, &resize(t, (101, 31))).expect("send");
    write_msg(&mut hung, &ClientMsg::NewTab { cwd_from: None }).expect("send");
    // Its session has been handed the op by then.
    poll_until("the hung window's second tab", || {
        older.spawner.specs().len() == 2
    });

    let mut peer = older.request();
    upgrading(&mut other);
    let state = peer.take_state();

    assert!(state.screens.contains_key(&t));
    assert_eq!(size(&script(&older.spawner, t).shared()), OLD);
}

#[test]
fn reply_at_pause_terminal_contract() {
    let scripts = ScriptedSpawner::new();
    let spawner = RepliesAtThePause {
        inner: scripts.clone(),
        signals: Signals {
            looked: unbounded().0,
            resuming: unbounded().0,
            go_on: bounded(0).1,
        },
    };
    witty_pty::testing::conformance::spawner(&spawner, Some(&scripts));
}
