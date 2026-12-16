//! Scrolls and resizes that wait for their terminal as an upgrade begins (ADR-0055): the screens are sent without what
//! they would do, and they are done after an abort.

use super::*;
use jetty_protocol::{Pos, PosRange, ScreenView, TerminalId};
use jetty_term::ports::{SharedTerm, TermGuard};

fn resize(t: u64, (cols, rows): (u16, u16)) -> ClientMsg {
    ClientMsg::Resize {
        term: TerminalId::from(t),
        cols,
        rows,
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
        let older = Older::start(LIVENESS);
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

    /// Has the ops wait, then the upgrade begin, and lets go of `t1` once everything is paused: the new server's end,
    /// with the state part read.
    fn upgrade(&mut self) -> (Peer, State) {
        let guard = lock(&self.t1.1);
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
    let pos = |line| Pos::new(ScreenView::Primary, line, 0);
    let all = ClientMsg::SelectRange {
        term: TerminalId::from(t),
        range: PosRange::new(pos(0), pos(LINES.try_into().expect("small"))),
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
