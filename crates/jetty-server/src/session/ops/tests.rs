use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

use jetty_core::{TerminalId, WindowId};
use jetty_protocol::{Pos, ServerMsg};
use jetty_pty::testing::{ScriptedSpawner, TerminalScript};
use jetty_term::ports::{
    EmulatorSettings, PtyError, SharedTerm, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};
use jetty_term::{TermEvent, TermState};
use parking_lot::Mutex;

use super::super::test_support::*;
use crate::client::Shown;
use crate::damage::DamageMap;
use crate::query::Query;
use crate::router::RouterMsg;
use crate::term_op::{TermAct, TermOp};

/// The size every terminal here starts at.
const SIZE: (u16, u16) = (20, 5);

const RESIZE: TermAct = TermAct::Resize { cols: 30, rows: 8 };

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
    fn shell_pid(&self) -> u32 {
        self.inner.shell_pid()
    }
    fn cwd(&self) -> Option<String> {
        self.inner.cwd()
    }
    fn begin_pause(&self) {
        self.inner.begin_pause();
    }
    fn kill(&self) {
        self.inner.kill();
    }
}

/// The router's copy of a terminal's handle, which a test can drop.
type Held = Arc<Mutex<Option<Arc<dyn TerminalIo>>>>;

/// A scripted terminal with 50 lines printed, as the router holds it.
struct Terminal {
    id: TerminalId,
    script: TerminalScript,
    state: SharedTerm,
    held: Held,
    handle: Weak<dyn TerminalIo>,
    damage: Arc<DamageMap>,
}

impl Terminal {
    fn new(id: u64) -> Self {
        Self::with_hook(id, |_| Box::new(|| {}))
    }

    /// Like [`new`](Self::new), its `resize` first calling what `hook` makes of the router's copy of the handle.
    fn with_hook(id: u64, hook: impl FnOnce(Held) -> Box<dyn Fn() + Send + Sync>) -> Self {
        let id = TerminalId::from(id);
        let spawner = ScriptedSpawner::new();
        let spec = SpawnSpec {
            shell: vec!["sh".into()],
            cols: SIZE.0,
            rows: SIZE.1,
            emulator: EmulatorSettings {
                scrollback: 100,
                kitty_keyboard: false,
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
            damage: Arc::default(),
        }
    }

    /// `act` on this terminal, asked by the fixture's window.
    fn op(&self, act: TermAct) -> TermOp {
        self.op_on(self.id, self.state.clone(), act)
    }

    /// `act` on terminal `t` of state `state`, with this terminal's handle.
    fn op_on(&self, t: TerminalId, state: SharedTerm, act: TermAct) -> TermOp {
        TermOp::new(
            t,
            WindowId::from(1),
            act,
            state,
            self.handle.clone(),
            Arc::clone(&self.damage),
        )
    }

    fn offset(&self) -> u32 {
        lock(&self.state).viewport_offset()
    }

    fn size(&self) -> (u16, u16) {
        lock(&self.state).size()
    }
}

/// How many times a hook ran.
fn counter() -> (Arc<AtomicUsize>, impl Fn() -> usize) {
    let n = Arc::new(AtomicUsize::new(0));
    let read = Arc::clone(&n);
    (n, move || read.load(Ordering::SeqCst))
}

#[test]
fn ops_run_in_the_order_sent() {
    let t = Terminal::new(1);
    let mut w = fixture().start();
    let guard = lock(&t.state);
    for act in [
        TermAct::Scroll(5),
        TermAct::ScrollToBottom,
        TermAct::Scroll(2),
        RESIZE,
        TermAct::ScrollToOffset(3),
    ] {
        assert!(w.out.op(t.op(act)));
    }
    w.reached();
    let while_locked = (guard.viewport_offset(), guard.size());
    drop(guard);
    w.sync();

    assert_eq!(while_locked, (0, SIZE), "nothing ran while locked");
    assert_eq!((t.offset(), t.size()), (3, (30, 8)));
    w.end();
}

#[test]
fn synced_waits_for_ops() {
    let t = Terminal::new(1);
    let mut w = fixture().start();
    let guard = lock(&t.state);
    assert!(w.out.op(t.op(TermAct::Scroll(4))));
    assert!(w.out.sync(1));
    // The notice, sent after both, is the first message.
    w.reached();
    drop(guard);
    assert_eq!(w.read(), ServerMsg::Synced { id: 1 });
    assert_eq!(t.offset(), 4, "applied by then");
    w.end();

    // A query and an op, each with its `Sync`.
    let mut f = fixture();
    let ask = || Query::new(t.id, Some(t.state.clone()), whole(&t.state), usize::MAX);
    let fill = |f: &mut Fixture| {
        f.hand_over(ask());
        f.hand_over_sync(1);
        f.hand_over_op(t.op(TermAct::Scroll(1)));
        f.hand_over_sync(2);
    };
    // The query is answered first: its `Synced` does not wait for the op.
    fill(&mut f);
    f.session.query_step_with(&mut Query::step).expect("step");
    assert!(matches!(f.read(), ServerMsg::SelectedText { .. }));
    assert_eq!(f.read(), ServerMsg::Synced { id: 1 });
    assert_eq!(f.queued(), 2, "the op and its sync wait");
    f.session.run_ops().expect("pass");
    assert_eq!(f.read(), ServerMsg::Synced { id: 2 });
    assert_eq!(t.offset(), 5);
    assert_eq!(f.queued(), 0);
    // The op is done first: neither `Synced` comes before the answer.
    fill(&mut f);
    f.session.run_ops().expect("pass");
    assert_eq!(t.offset(), 6);
    assert_eq!(f.queued(), 3, "both syncs wait for the query");
    f.session.query_step_with(&mut Query::step).expect("step");
    assert!(matches!(f.read(), ServerMsg::SelectedText { .. }));
    assert_eq!(f.read(), ServerMsg::Synced { id: 1 });
    assert_eq!(f.read(), ServerMsg::Synced { id: 2 });
    assert_eq!(f.queued(), 0);
}

#[test]
fn a_scroll_overtakes_a_running_search() {
    let mut f = fixture();
    let io = Terminal::new(2);
    let t = TerminalId::from(1);
    let (state, long) = long_search(t);
    assert!(f.out.query(long));
    assert!(f.session.turn_with(&mut Query::step).expect("turn"));
    assert!(!f.session.line.is_empty(), "the search needs more steps");

    let scroll = io.op_on(t, state.clone(), TermAct::Scroll(5));
    assert!(f.out.op(scroll));
    assert!(f.session.turn_with(&mut Query::step).expect("turn"));
    assert_eq!(lock(&state).viewport_offset(), 5, "scrolled in one turn");
    assert!(!f.session.line.is_empty(), "the search still runs");
    while !f.session.line.is_empty() {
        assert!(f.session.turn_with(&mut Query::step).expect("turn"));
    }
    assert!(matches!(
        f.read(),
        ServerMsg::SearchResult { request: 1, .. }
    ));
    assert_eq!(f.queued(), 0);
}

/// An op taken in after a pass, with a query behind it: the query step that follows the pass is not the query's.
#[test]
fn a_query_waits_for_an_op_sent_before_it() {
    let mut f = fixture();
    let t = Terminal::new(1);
    f.hand_over_op(t.op(TermAct::Scroll(1)));
    let ask = whole(&t.state);
    f.hand_over(Query::new(t.id, Some(t.state.clone()), ask, usize::MAX));
    f.session.query_step_with(&mut Query::step).expect("step");
    assert_eq!(f.queued(), 2, "the query was answered before the op ran");
    f.session.run_ops().expect("pass");
    f.session.query_step_with(&mut Query::step).expect("step");
    assert!(matches!(f.read(), ServerMsg::SelectedText { .. }));
    assert_eq!(f.queued(), 0);
}

/// Every op comes while the one before it waits for a lock, so the line is never empty. An update of another terminal
/// is written all the same, with an op still waiting.
#[test]
fn a_flood_of_ops_leaves_room_for_a_push() {
    let mut fixture = fixture();
    let (first, second, shown) = (Terminal::new(1), Terminal::new(2), Terminal::new(3));
    fixture.session.show(vec![Shown {
        id: shown.id,
        state: shown.state.clone(),
    }]);
    let (first_locked, second_locked) = (lock(&first.state), lock(&second.state));
    fixture.hand_over_op(first.op(RESIZE));
    let mut window = fixture.start();
    assert!(window.out.op(second.op(RESIZE)));
    // The first op's wait took in the second.
    window.reached();
    drop(first_locked);
    let update = window.read();
    let second_size = second_locked.size();
    drop(second_locked);
    assert!(
        matches!(&update, ServerMsg::TermUpdate(u) if u.term == shown.id.into()),
        "{update:?}"
    );
    assert_eq!(second_size, SIZE, "the second op still waited");
    window.sync();
    assert_eq!((first.size(), second.size()), ((30, 8), (30, 8)));
    window.end();
}

/// The window comes to show a terminal while an op waits, and nothing else happens: its first update is written.
#[test]
fn a_terminal_shown_while_an_op_waits_is_pushed() {
    let (t, shown) = (Terminal::new(1), Terminal::new(2));
    let mut w = fixture().start();
    let guard = lock(&t.state);
    assert!(w.out.op(t.op(TermAct::Scroll(1))));
    assert!(w.out.show(vec![Shown {
        id: shown.id,
        state: shown.state.clone(),
    }]));
    w.reached();
    drop(guard);
    let update = w.read();
    assert!(
        matches!(&update, ServerMsg::TermUpdate(u) if u.term == shown.id.into()),
        "{update:?}"
    );
    w.end();
}

#[test]
fn a_panicking_op_stops_that_terminal_only() {
    let mut f = fixture();
    let (n, calls) = counter();
    let bad = Terminal::with_hook(1, |_| {
        Box::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
            panic!("deliberate panic in an op");
        })
    });
    let good = Terminal::new(2);
    let reported = |f: &Fixture| {
        f.router
            .try_iter()
            .map(|m| matches!(m, RouterMsg::TermPanicked(t, "resize") if t == bad.id))
            .collect::<Vec<bool>>()
    };
    f.hand_over_op(bad.op(RESIZE));
    f.hand_over_op(bad.op(RESIZE));
    f.hand_over_op(bad.op(TermAct::Scroll(3)));
    f.hand_over_op(good.op(TermAct::Scroll(4)));
    f.hand_over_sync(1);
    f.session.run_ops().expect("pass");
    assert_eq!(reported(&f), [true], "the router is told once");
    assert_eq!((calls(), bad.offset()), (1, 0), "the next ops are skipped");
    assert_eq!(good.offset(), 4);
    assert_eq!(f.read(), ServerMsg::Synced { id: 1 });
    assert_eq!(f.queued(), 0);
    assert_eq!(f.session.out.latest.queued_bytes(), 0, "bytes drift");

    // The exit is handled between two ops, so the terminal is no longer remembered as one that panicked. Another
    // session still holds a copy of its handle for an op of its own.
    f.session.forget(bad.id);
    f.hand_over_op(bad.op(RESIZE));
    f.hand_over_op(bad.op(RESIZE));
    f.hand_over_sync(2);
    f.session.run_next_op().expect("op");
    assert_eq!(calls(), 2);
    f.session.forget(bad.id);
    assert!(bad.handle.upgrade().is_some(), "a copy is held");
    f.session.run_next_op().expect("op");
    assert_eq!(calls(), 2, "run after the exit");
    assert_eq!(reported(&f), [true], "reported after the exit");
    assert!(
        f.session.panicked.is_empty(),
        "remembered for good after its exit"
    );
    assert_eq!(f.read(), ServerMsg::Synced { id: 2 });
    assert_eq!(f.queued(), 0);
}

#[test]
fn an_op_on_an_ended_terminal_is_skipped() {
    let (n, calls) = counter();
    let t = Terminal::with_hook(1, |_| {
        Box::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
        })
    });
    let mut w = fixture().start();
    let guard = lock(&t.state);
    assert!(w.out.op(t.op(RESIZE)));
    w.reached();
    t.held.lock().take();
    drop(guard);
    w.sync();
    assert_eq!((calls(), t.size()), (0, SIZE), "resized after its end");
    assert_eq!(t.handle.strong_count(), 0, "the session holds a handle");
    w.end();
}

/// The router lets go of the terminal in the middle of the op, so the op's copy of the handle is the last. The terminal
/// is paused with output waiting: the drop of that copy parses it, which takes the terminal's lock.
#[test]
fn the_last_handle_is_dropped_with_the_lock_let_go() {
    let t = Terminal::with_hook(1, |held| {
        Box::new(move || {
            held.lock().take();
        })
    });
    t.handle.upgrade().expect("held").begin_pause();
    t.script.output(b"tail");
    let mut w = fixture().start();
    assert!(w.out.op(t.op(RESIZE)));
    // A session that waits for itself never answers, and this read fails.
    w.sync();
    assert_eq!(t.handle.strong_count(), 0, "the session holds a handle");
    assert_eq!(t.size(), (30, 8));
    let vt = lock(&t.state).state_as_vt();
    assert!(
        String::from_utf8_lossy(&vt).contains("tail"),
        "what waited was parsed"
    );
    w.end();
}

/// A close that comes while an op waits for its terminal: the ops are dropped, unrun, and what else waits is answered in
/// order, without the lock.
#[test]
fn a_close_drops_the_ops_that_wait() {
    let mut f = fixture();
    let t = Terminal::new(1);
    let ask = whole(&t.state);
    f.hand_over_op(t.op(TermAct::Scroll(1)));
    f.hand_over_sync(1);
    f.hand_over(Query::new(t.id, Some(t.state.clone()), ask, usize::MAX));
    f.hand_over_op(t.op(TermAct::Scroll(1)));
    f.hand_over_sync(2);
    f.out.close(ServerMsg::WindowClosed);
    let guard = lock(&t.state);
    let latest = Arc::clone(&f.session.out.latest);
    let session = f.session;
    let ended = std::thread::spawn(move || session.run());
    let got: Vec<ServerMsg> = std::iter::from_fn(|| f.peer.read_msg().ok().flatten()).collect();
    let offset = guard.viewport_offset();
    drop(guard);
    ended.join().expect("the session");
    assert!(
        matches!(
            &got[..],
            [
                ServerMsg::Synced { id: 1 },
                ServerMsg::SelectedText { text },
                ServerMsg::Synced { id: 2 },
                ServerMsg::WindowClosed,
            ] if text.is_empty()
        ),
        "{got:?}"
    );
    assert_eq!((offset, t.offset()), (0, 0), "no op ran");
    assert_eq!((latest.queued_msgs(), latest.queued_bytes()), (0, 0));
}

/// A resize and the relative scrolls always wake who shows the terminal; the absolute ones when they moved the viewport.
#[test]
fn an_op_marks_the_damage_it_did() {
    let gone = Pos::new(jetty_protocol::ScreenView::Primary, 1_000_000, 0);
    for (act, marks) in [
        (TermAct::Resize { cols: 20, rows: 5 }, true),
        (TermAct::Scroll(0), true),
        (TermAct::ScrollToBottom, true),
        (TermAct::ScrollToOffset(0), false),
        (TermAct::ScrollToOffset(2), true),
        (TermAct::ScrollTo(gone), false),
    ] {
        let mut f = fixture();
        let t = Terminal::new(1);
        t.damage
            .set_shown(&f.session.damage, &[], &[t.id], Some(t.id));
        f.hand_over_op(t.op(act));
        f.session.run_ops().expect("pass");
        let mut dirty = Vec::new();
        f.session.damage.take_into(&mut dirty);
        assert_eq!(!dirty.is_empty(), marks, "{act:?}");
    }
}
