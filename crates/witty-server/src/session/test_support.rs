//! What the session's unit tests share: a session on one end of a socket, and terminals to ask it about.

use std::os::fd::OwnedFd;
use std::sync::{Arc, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use parking_lot::Mutex;
use witty_core::{TerminalId, WindowId};
use witty_platform::{Stream, accept, connect_at, listen_at, set_read_timeout};
use witty_protocol::{FrameReader, Pos, SearchFrom, SearchQuery, ServerMsg};
use witty_pty::testing::{ScriptedSpawner, TerminalScript};
use witty_term::ports::{
    EmulatorSettings, PtyError, SharedTerm, SpawnSpec, TermGuard, TerminalIo, TerminalSink,
    TerminalSpawner,
};
use witty_term::{EventBatch, TermEvent, TermState};

use super::Session;
use crate::client::{Control, Latest, Outbox, Outgoing, QueueBudget, SharedStream, outbox};
use crate::damage::{ClientDamage, DamageMap};
use crate::latency::KeyStamps;
use crate::query::{Ask, Query};
use crate::router::RouterMsg;
use crate::term_op::{OpTurn, TermAct, TermOp};

fn read(peer: &mut FrameReader<Stream>) -> ServerMsg {
    match peer.read_msg::<ServerMsg>() {
        Ok(Some(m)) => m,
        other => panic!("expected a message, got {other:?}"),
    }
}

/// `state`'s lock, as a PTY reader feeding a long batch holds it.
pub(super) fn lock(state: &SharedTerm) -> TermGuard<'_> {
    state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free")
}

/// A session on one end of a socket: its outbox, the other end, and the
/// router's inbox it reports to.
pub(super) struct Fixture {
    pub(super) session: Session,
    pub(super) out: Outbox,
    pub(super) peer: FrameReader<Stream>,
    pub(super) router: Receiver<RouterMsg>,
    _ctl: Sender<Control>,
    _dir: tempfile::TempDir,
}

pub(super) fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = listen_at(&path).expect("listen");
    let peer = connect_at(&path).expect("connect");
    set_read_timeout(&peer, Some(Duration::from_secs(5))).expect("timeout");
    let stream = SharedStream::new(accept(&listener).expect("accept"));
    let (out, inbox) = outbox(QueueBudget::default());
    let (ctl_tx, ctl_rx) = bounded(1);
    let (wake_tx, wake_rx) = bounded(1);
    let (router_tx, router) = unbounded();
    let session = Session::new(
        WindowId::from(1),
        stream,
        inbox,
        ctl_rx,
        wake_rx,
        Arc::new(ClientDamage::new(wake_tx)),
        Instant::now(),
        Arc::new(KeyStamps::new(false)),
        router_tx,
    );
    Fixture {
        session,
        out,
        peer: FrameReader::new(peer),
        router,
        _ctl: ctl_tx,
        _dir: dir,
    }
}

impl Fixture {
    /// Hands `q` over as the router does, and has the session take it in.
    pub(super) fn hand_over(&mut self, q: Query) {
        assert!(self.out.query(q));
        let Ok(Outgoing::Query(q)) = self.session.out.rx.try_recv() else {
            panic!("a query queued");
        };
        let s = &mut self.session;
        s.line
            .add_query(q, &mut s.stream, &s.out.latest)
            .expect("taken in");
    }

    /// Hands `op` over as the router does, and has the session take it in.
    pub(super) fn hand_over_op(&mut self, op: TermOp) {
        assert!(self.out.op(op));
        let Ok(Outgoing::Op(op)) = self.session.out.rx.try_recv() else {
            panic!("an op queued");
        };
        self.session.line.add_op(op);
    }

    /// Hands a `Sync { id }` over as the router does, and has the session take
    /// it in.
    pub(super) fn hand_over_sync(&mut self, id: u64) {
        assert!(self.out.sync(id));
        let Ok(Outgoing::Sync(id)) = self.session.out.rx.try_recv() else {
            panic!("a sync queued");
        };
        let s = &mut self.session;
        s.line
            .add_sync(id, &mut s.stream, &s.out.latest)
            .expect("taken in");
    }

    pub(super) fn read(&mut self) -> ServerMsg {
        read(&mut self.peer)
    }

    pub(super) fn queued(&self) -> usize {
        self.session.out.latest.queued_msgs()
    }
}

pub(super) fn terminal(text: &[u8]) -> SharedTerm {
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    state.with(|s| s.feed(text, Instant::now(), &mut EventBatch::new()));
    state
}

pub(super) fn whole(state: &SharedTerm) -> Ask {
    Ask::Text {
        range: state.with(|s| crate::query::tests::whole_range(s)),
        block: false,
    }
}

/// A search for `x`, back from the bottom of a terminal made by [`terminal`].
pub(super) fn search(request: u32) -> Ask {
    let pattern = witty_protocol::WireText::try_new("x".to_owned()).expect("within the cap");
    let mut query = SearchQuery::new(pattern, Pos::default());
    query.from = SearchFrom::Edge(witty_protocol::ScreenView::Primary);
    Ask::Search { request, query }
}

/// A 5000-line terminal and `search(1)` on it from its last line back: no
/// line holds an `x`, so the search reads every line, a chunk a turn, and
/// finds nothing.
pub(super) fn long_search(t: TerminalId) -> (SharedTerm, Query) {
    let state = SharedTerm::new(TermState::new(20, 5, 5000));
    for n in 0..5000 {
        state.with(|s| {
            s.feed(
                format!("line {n}\r\n").as_bytes(),
                Instant::now(),
                &mut EventBatch::new(),
            );
        });
    }
    let Ask::Search { request, mut query } = search(1) else {
        unreachable!("`search` asks a search");
    };
    query.from = SearchFrom::At(state.with(|s| crate::query::tests::whole_range(s)).end);
    let ask = Ask::Search { request, query };
    let q = Query::new(t, Some(state.clone()), ask, 100);
    (state, q)
}

/// A [`Fixture`] whose session runs on its own thread, as a window's does.
pub(super) struct Running {
    pub(super) out: Outbox,
    latest: Arc<Latest>,
    peer: FrameReader<Stream>,
    thread: JoinHandle<()>,
    /// What the session needs to go on: its reader's and its router's ends, and its socket's folder.
    _kept: (Sender<Control>, Receiver<RouterMsg>, tempfile::TempDir),
}

impl Fixture {
    pub(super) fn start(self) -> Running {
        let Self {
            session,
            out,
            peer,
            router,
            _ctl: ctl,
            _dir: dir,
        } = self;
        Running {
            out,
            latest: Arc::clone(&session.out.latest),
            peer,
            thread: std::thread::spawn(move || session.run()),
            _kept: (ctl, router, dir),
        }
    }
}

impl Running {
    /// The next message; a failure when none comes within the peer's read
    /// timeout.
    pub(super) fn read(&mut self) -> ServerMsg {
        read(&mut self.peer)
    }

    /// Has the session take in and act on all handed over before, whether or
    /// not an op waits for its terminal: a notice sent now is the next
    /// message. Fails if another message comes before it.
    pub(super) fn reached(&mut self) {
        assert_eq!(self.reached_past(), []);
    }

    /// Like [`reached`](Self::reached), returning the messages that came
    /// before the notice.
    pub(super) fn reached_past(&mut self) -> Vec<ServerMsg> {
        let mark = ServerMsg::notice("reached");
        assert!(self.out.msg(mark.clone()));
        std::iter::from_fn(|| Some(self.read()).filter(|m| *m != mark)).collect()
    }

    /// Waits until everything handed over before is done. Fails if another
    /// message comes before its `Synced`.
    pub(super) fn sync(&mut self) {
        assert!(self.out.sync(u64::MAX));
        assert_eq!(self.read(), ServerMsg::Synced { id: u64::MAX });
    }

    /// Lets go of the window, as the router does, and waits for the session to
    /// end: nothing may be left counted.
    pub(super) fn end(self) {
        assert_eq!(self.latest.queued_msgs(), 0, "messages drift");
        assert_eq!(self.latest.queued_bytes(), 0, "bytes drift");
        drop(self.out);
        self.thread.join().expect("the session");
    }
}

/// The size a [`Terminal`] starts at.
pub(super) const SIZE: (u16, u16) = (20, 5);

/// Hears nothing.
struct NoSink;

impl TerminalSink for NoSink {
    fn damaged(&self, _t: TerminalId) {}
    fn events(&self, _t: TerminalId, _ev: Vec<TermEvent>) {}
    fn exited(&self, _t: TerminalId, _code: Option<i32>) {}
}

/// A terminal whose `resize` first calls `on_resize`, under the terminal's lock as its caller holds it.
struct Hooked {
    inner: Box<dyn TerminalIo>,
    on_resize: Box<dyn Fn() + Send + Sync>,
}

impl TerminalIo for Hooked {
    fn shared(&self) -> &SharedTerm {
        self.inner.shared()
    }
    fn write(&self, bytes: Vec<u8>) {
        self.inner.write(bytes);
    }
    fn resize(&self, state: &mut TermState, cols: u16, rows: u16) -> Result<(), PtyError> {
        (self.on_resize)();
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
        self.inner.begin_pause();
    }
    fn await_pause(&self, deadline: Instant) -> Result<(), PtyError> {
        self.inner.await_pause(deadline)
    }
    fn resume(&self) {
        self.inner.resume();
    }
    fn kill(&self) {
        self.inner.kill();
    }
    fn keeper_fds(&self) -> std::io::Result<(OwnedFd, OwnedFd)> {
        self.inner.keeper_fds()
    }
}

/// The router's copy of a terminal's handle, which a test can drop.
pub(super) type Held = Arc<Mutex<Option<Arc<dyn TerminalIo>>>>;

/// A scripted terminal with 50 lines printed, as the router holds it.
pub(super) struct Terminal {
    pub(super) id: TerminalId,
    pub(super) script: TerminalScript,
    pub(super) state: SharedTerm,
    pub(super) held: Held,
    pub(super) handle: Weak<dyn TerminalIo>,
    pub(super) turn: Arc<OpTurn>,
    pub(super) damage: Arc<DamageMap>,
}

impl Terminal {
    pub(super) fn new(id: u64) -> Self {
        Self::with_hook(id, |_| Box::new(|| {}))
    }

    /// Like [`new`](Self::new), its `resize` first calling what `hook` makes of the router's copy of the handle.
    pub(super) fn with_hook(
        id: u64,
        hook: impl FnOnce(Held) -> Box<dyn Fn() + Send + Sync>,
    ) -> Self {
        let id = TerminalId::from(id);
        let spawner = ScriptedSpawner::new();
        let spec = SpawnSpec {
            shell: vec!["sh".into()],
            cols: SIZE.0,
            rows: SIZE.1,
            emulator: EmulatorSettings {
                colors: None,
                scrollback: 100,
                kitty_keyboard: false,
                grapheme_clustering: false,
            },
            ..SpawnSpec::default()
        };
        let inner = spawner.spawn(id, spec, Arc::new(NoSink)).expect("spawned");
        let script = spawner.terminal(id).expect("just spawned");
        for n in 0..50 {
            script.output(format!("line {n}\r\n").as_bytes());
        }
        let held = Held::default();
        let io: Arc<dyn TerminalIo> = Arc::new(Hooked {
            inner,
            on_resize: hook(Arc::clone(&held)),
        });
        let handle = Arc::downgrade(&io);
        *held.lock() = Some(io);
        Self {
            id,
            state: script.shared(),
            script,
            held,
            handle,
            turn: Arc::default(),
            damage: Arc::default(),
        }
    }

    /// `act` on this terminal, asked by the fixture's window.
    pub(super) fn op(&self, act: TermAct) -> TermOp {
        self.op_from(WindowId::from(1), act)
    }

    /// `act` on this terminal, asked by window `w`.
    pub(super) fn op_from(&self, w: WindowId, act: TermAct) -> TermOp {
        self.op_for(w, self.id, self.state.clone(), act)
    }

    /// `act` on terminal `t` of state `state`, with this terminal's handle.
    pub(super) fn op_on(&self, t: TerminalId, state: SharedTerm, act: TermAct) -> TermOp {
        self.op_for(WindowId::from(1), t, state, act)
    }

    fn op_for(&self, w: WindowId, t: TerminalId, state: SharedTerm, act: TermAct) -> TermOp {
        TermOp::new(
            t,
            w,
            act,
            state,
            self.handle.clone(),
            Arc::clone(&self.turn),
            Arc::clone(&self.damage),
        )
    }

    pub(super) fn offset(&self) -> u32 {
        lock(&self.state).viewport_offset()
    }

    pub(super) fn size(&self) -> (u16, u16) {
        lock(&self.state).size()
    }
}

#[test]
fn resize_hook_terminal_contract() {
    let terminal = Terminal::new(1);
    let io = terminal.handle.upgrade().expect("held terminal");
    witty_pty::testing::conformance::terminal_io(&*io, SIZE, Some(&terminal.script));
}
