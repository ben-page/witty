use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crossbeam_channel::unbounded;
use witty_core::TerminalId;
use witty_protocol::{Pos, ServerMsg};

use super::super::test_support::*;
use crate::client::Shown;
use crate::query::Query;
use crate::router::RouterMsg;
use crate::router::test_support::capture_logs;
use crate::term_op::TermAct;

const RESIZE: TermAct = TermAct::Resize {
    cols: 30,
    rows: 8,
    cell_px: None,
};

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

/// An op is added in every op's lock wait, so no op ends with the line empty for as long as the flood lasts: two
/// terminals in turn, the next one locked before the last is let go. An update of another terminal is written within it.
#[test]
fn a_flood_of_ops_leaves_room_for_a_push() {
    /// Bounds the flood, so a session that only runs ops fails instead of going on for good.
    const OPS: usize = 50;
    let (ran_tx, ran) = unbounded();
    let flooded = [1, 2].map(|id| {
        let ran_tx = ran_tx.clone();
        Terminal::with_hook(id, |_| {
            Box::new(move || ran_tx.send(id).expect("the test listens"))
        })
    });
    let shown = Terminal::new(3);
    let mut fixture = fixture();
    fixture.session.show(vec![Shown {
        id: shown.id,
        state: shown.state.clone(),
    }]);
    let mut locked = lock(&flooded[0].state);
    fixture.hand_over_op(flooded[0].op(RESIZE));
    let mut window = fixture.start();
    let mut updates = Vec::new();
    let mut order = Vec::new();
    for n in 1..OPS {
        let next = &flooded[n % 2];
        assert!(window.out.op(next.op(RESIZE)));
        // The session took it in, and the op before it has not run: its terminal is locked.
        updates.extend(window.reached_past());
        let next = lock(&next.state);
        drop(std::mem::replace(&mut locked, next));
        // Not locked again before that op ran, so each op waits for one lock only.
        order.push(ran.recv_timeout(Duration::from_secs(5)));
    }
    drop(locked);
    assert!(
        matches!(&updates[..], [ServerMsg::TermUpdate(u)] if u.term == shown.id.into()),
        "the updates written while {OPS} ops came one by one: {updates:?}"
    );
    assert!(
        order
            .iter()
            .zip([1, 2].iter().cycle())
            .all(|(got, id)| *got == Ok(*id)),
        "{order:?}"
    );
    window.sync();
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

/// The session hears of the exit while the op waits, and another session still holds a copy of the handle for an op of
/// its own: the op is skipped all the same.
#[test]
fn an_op_whose_terminal_exits_while_it_waits_is_skipped() {
    let (n, calls) = counter();
    let t = Terminal::with_hook(1, |_| {
        Box::new(move || {
            n.fetch_add(1, Ordering::SeqCst);
        })
    });
    let mut w = fixture().start();
    let guard = lock(&t.state);
    assert!(w.out.op(t.op(RESIZE)));
    assert!(w.out.op(t.op(TermAct::Scroll(3))));
    // Taken in, so the exit comes in the first op's wait.
    w.reached();
    w.out.forget(t.id);
    w.reached();
    drop(guard);
    w.sync();
    assert!(t.handle.upgrade().is_some(), "a copy is held");
    assert_eq!((calls(), t.size(), t.offset()), (0, SIZE, 0));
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
    let ended = std::thread::spawn(move || capture_logs(|| session.run()));
    let got: Vec<ServerMsg> = std::iter::from_fn(|| f.peer.read_msg().ok().flatten()).collect();
    let offset = guard.viewport_offset();
    drop(guard);
    let log = ended.join().expect("the session");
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
    assert!(log.contains("still waiting at the close ops=2"), "{log}");
    assert_eq!((latest.queued_msgs(), latest.queued_bytes()), (0, 0));
}

/// A resize and the relative scrolls always wake who shows the terminal; the absolute ones when they moved the viewport.
#[test]
fn an_op_marks_the_damage_it_did() {
    let gone = Pos::new(witty_protocol::ScreenView::Primary, 1_000_000, 0);
    for (act, marks) in [
        (
            TermAct::Resize {
                cols: 20,
                rows: 5,
                cell_px: None,
            },
            true,
        ),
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
