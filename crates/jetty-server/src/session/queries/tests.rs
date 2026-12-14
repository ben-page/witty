use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use jetty_core::WindowId;
use jetty_platform::{Stream, accept, connect_at, listen_at, set_read_timeout};
use jetty_protocol::{FrameReader, Pos, SearchFrom, SearchOutcome, SearchQuery, ServerMsg};
use jetty_term::EventBatch;
use jetty_term::ports::SharedTerm;

use super::*;
use crate::client::{Control, Outbox, Outgoing, QueueBudget, outbox};
use crate::damage::ClientDamage;
use crate::latency::KeyStamps;
use crate::query::Ask;
use crate::router::RouterMsg;

/// A session on one end of a socket: its outbox, the other end, and the
/// router's inbox it reports to.
struct Fixture {
    session: Session,
    out: Outbox,
    peer: FrameReader<Stream>,
    router: Receiver<RouterMsg>,
    _ctl: Sender<Control>,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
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
    fn hand_over(&mut self, q: Query) {
        assert!(self.out.query(q));
        let Ok(Outgoing::Query(q)) = self.session.out.rx.try_recv() else {
            panic!("a query queued");
        };
        let s = &mut self.session;
        s.queries
            .arrive(q, &mut s.stream, &s.out.latest)
            .expect("taken in");
    }

    fn read(&mut self) -> ServerMsg {
        match self.peer.read_msg::<ServerMsg>() {
            Ok(Some(m)) => m,
            other => panic!("expected a message, got {other:?}"),
        }
    }

    fn queued(&self) -> usize {
        self.session.out.latest.queued_msgs()
    }
}

fn terminal(text: &[u8]) -> SharedTerm {
    let state = SharedTerm::new(TermState::new(10, 3, 0));
    state.with(|s| s.feed(text, Instant::now(), &mut EventBatch::new()));
    state
}

fn whole(state: &SharedTerm) -> Ask {
    Ask::Text {
        range: state.with(|s| crate::query::tests::whole_range(s)),
        block: false,
    }
}

/// A search for `x`, back from the bottom of a terminal made by [`terminal`].
fn search(request: u32) -> Ask {
    Ask::Search {
        request,
        query: SearchQuery::new(
            jetty_protocol::WireText::try_new("x".to_owned()).expect("within the cap"),
            Pos::new(jetty_protocol::ScreenView::Primary, 2, 9),
        ),
    }
}

/// Standards §2: a panic in a query step answers that query empty and
/// stops the session reading the terminal, not the session.
#[test]
fn a_panicking_query_step_answers_empty_and_reports_it() {
    let mut f = fixture();
    let (bad, good) = (TerminalId::from(1), TerminalId::from(2));
    let (bad_state, good_state) = (terminal(b"oops"), terminal(b"fine"));
    f.hand_over(Query::new(
        bad,
        Some(bad_state.clone()),
        whole(&bad_state),
        100,
    ));
    f.hand_over(Query::new(
        bad,
        Some(bad_state.clone()),
        whole(&bad_state),
        100,
    ));
    f.hand_over(Query::new(
        good,
        Some(good_state.clone()),
        whole(&good_state),
        100,
    ));
    assert_eq!(f.queued(), 3, "counted from the hand-over");

    let steps = std::cell::Cell::new(0);
    let mut step = |q: &mut Query, s: &TermState| {
        steps.set(steps.get() + 1);
        assert!(q.term() != bad, "deliberate panic in a query step");
        q.step(s)
    };
    f.session.query_step_with(&mut step).expect("step");
    assert_eq!(
        f.read(),
        ServerMsg::SelectedText {
            text: jetty_protocol::WireText::default()
        }
    );
    assert!(
        matches!(f.router.try_recv(), Ok(RouterMsg::TermPanicked(t, "query")) if t == bad),
        "the terminal is reported"
    );
    // The next query of that terminal is answered empty without a step.
    f.session.query_step_with(&mut step).expect("step");
    assert_eq!(
        f.read(),
        ServerMsg::SelectedText {
            text: jetty_protocol::WireText::default()
        }
    );
    assert_eq!(steps.get(), 1, "the terminal is not read again");
    assert!(f.router.try_recv().is_err(), "reported once");
    // Another terminal's query is still answered.
    f.session.query_step_with(&mut step).expect("step");
    let ServerMsg::SelectedText { text } = f.read() else {
        panic!("a selection");
    };
    assert!(text.starts_with("fine"), "{text:?}");
    assert!(f.session.queries.is_empty());
    assert_eq!(f.queued(), 0, "uncounted once answered");
}

#[test]
fn a_superseded_search_is_answered_at_once() {
    let mut f = fixture();
    let (t, other) = (TerminalId::from(1), TerminalId::from(2));
    let state = terminal(b"x");
    f.hand_over(Query::new(t, Some(state.clone()), search(1), 100));
    f.hand_over(Query::new(other, Some(state.clone()), search(2), 100));
    f.hand_over(Query::new(t, Some(state.clone()), search(3), 100));
    // Written while taking the newer one in, before any step.
    assert_eq!(
        f.read(),
        ServerMsg::SearchResult {
            term: t.into(),
            request: 1,
            outcome: SearchOutcome::Gone,
        }
    );
    assert_eq!(f.queued(), 2);
    for request in [2, 3] {
        f.session.query_step_with(&mut Query::step).expect("step");
        assert!(
            matches!(
                f.read(),
                ServerMsg::SearchResult { request: r, outcome: SearchOutcome::Found(_), .. } if r == request
            ),
            "{request}"
        );
    }
    assert_eq!(f.queued(), 0);
}

#[test]
fn a_selection_over_the_limit_is_answered_empty_with_a_notice() {
    let mut f = fixture();
    let state = terminal(b"0123456789abcdef");
    f.hand_over(Query::new(
        TerminalId::from(1),
        Some(state.clone()),
        whole(&state),
        4,
    ));
    f.session.query_step_with(&mut Query::step).expect("step");
    assert_eq!(
        f.read(),
        ServerMsg::SelectedText {
            text: jetty_protocol::WireText::default()
        }
    );
    assert!(matches!(f.read(), ServerMsg::Notice { text } if text.contains("not copied")));
    assert_eq!(f.queued(), 0);
}

/// A query whose terminal is locked does not hold up the router's other
/// messages, and one superseded while it waits is not stepped.
#[test]
fn a_query_superseded_while_waiting_for_its_lock_gives_up_the_wait() {
    let mut f = fixture();
    let t = TerminalId::from(1);
    let state = terminal(b"x");
    f.hand_over(Query::new(t, Some(state.clone()), search(1), 100));
    // Stands in for a PTY reader holding the lock through a long batch.
    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    // Queued while the session waits: a notice, then a newer search.
    assert!(f.out.msg(ServerMsg::notice("hi")));
    assert!(
        f.out
            .query(Query::new(t, Some(state.clone()), search(2), 100))
    );
    let gave_up = std::thread::scope(|s| {
        let (done_tx, done) = bounded(1);
        let session = &mut f.session;
        let stepper = s.spawn(move || {
            let stepped = session.query_step_with(&mut Query::step);
            let _ = done_tx.send(());
            stepped
        });
        // Released before asserting, so a regression fails, not hangs.
        let gave_up = done.recv_timeout(Duration::from_secs(10)).is_ok();
        drop(guard);
        stepper.join().expect("stepper").expect("step");
        gave_up
    });
    assert!(gave_up, "the wait went on with the lock held");
    assert_eq!(f.read(), ServerMsg::notice("hi"));
    assert!(matches!(
        f.read(),
        ServerMsg::SearchResult {
            request: 1,
            outcome: SearchOutcome::Gone,
            ..
        }
    ));
    f.session.query_step_with(&mut Query::step).expect("step");
    assert!(matches!(
        f.read(),
        ServerMsg::SearchResult {
            request: 2,
            outcome: SearchOutcome::Found(_),
            ..
        }
    ));
    assert_eq!(f.queued(), 0);
}

/// A long unlocked query takes one chunk per turn, and every message ready
/// at a turn's look is written before that turn's chunk (not one message per
/// chunk), so the window's own updates do not wait on its query.
#[test]
fn every_ready_message_is_written_before_the_next_chunk() {
    const MESSAGES: usize = 3;
    let mut f = fixture();
    let t = TerminalId::from(1);
    let state = SharedTerm::new(TermState::new(20, 5, 1000));
    for n in 0..2000 {
        state.with(|s| {
            s.feed(
                format!("line {n}\r\n").as_bytes(),
                Instant::now(),
                &mut EventBatch::new(),
            );
        });
    }
    assert!(f.out.query(Query::new(
        t,
        Some(state.clone()),
        whole(&state),
        usize::MAX
    )));
    for n in 0..MESSAGES {
        assert!(f.out.msg(ServerMsg::notice(n.to_string())));
    }
    let steps = std::cell::Cell::new(0);
    let mut step = |q: &mut Query, s: &TermState| {
        steps.set(steps.get() + 1);
        q.step(s)
    };
    // The first turn: the query is taken in (it was queued first), then the
    // messages behind it are all written, then one chunk.
    assert!(f.session.turn_with(&mut step).expect("turn"));
    assert_eq!(steps.get(), 1, "one chunk in the turn");
    assert!(!f.session.queries.is_empty(), "the query needs more chunks");
    assert_eq!(f.queued(), 1, "only the unanswered query is still counted");
    let mut turns = 1;
    while !f.session.queries.is_empty() {
        assert!(f.session.turn_with(&mut step).expect("turn"));
        turns += 1;
        assert!(turns < 100, "the query never finished");
    }
    assert!(steps.get() >= 2, "several chunks: {}", steps.get());
    for n in 0..MESSAGES {
        assert_eq!(
            f.read(),
            ServerMsg::notice(n.to_string()),
            "in arrival order"
        );
    }
    assert!(matches!(f.read(), ServerMsg::SelectedText { .. }));
    assert_eq!(f.queued(), 0);
}

/// A window that lets go while a query runs, with nothing queued, ends the
/// session at the next turn: its disconnect is looked at even though no
/// message is ready.
#[test]
fn a_window_that_lets_go_while_a_query_runs_ends_the_session() {
    let mut f = fixture();
    let t = TerminalId::from(1);
    let state = SharedTerm::new(TermState::new(20, 5, 1000));
    for n in 0..2000 {
        state.with(|s| {
            s.feed(
                format!("line {n}\r\n").as_bytes(),
                Instant::now(),
                &mut EventBatch::new(),
            );
        });
    }
    f.hand_over(Query::new(
        t,
        Some(state.clone()),
        whole(&state),
        usize::MAX,
    ));
    // The query's first chunk leaves it unfinished, so the session keeps turning.
    assert!(f.session.turn_with(&mut Query::step).expect("turn"));
    assert!(!f.session.queries.is_empty(), "the query needs more chunks");
    drop(f.out);
    assert!(!f.session.turn_with(&mut Query::step).expect("turn"));
}

/// A 5000-line terminal and `search(1)` on it from its last line back: no
/// line holds an `x`, so the search reads every line, a chunk a turn, and
/// finds nothing.
fn long_search(t: TerminalId) -> (SharedTerm, Query) {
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

/// A `Sync` handed over behind a query still running: its `Synced` is written
/// after that query's answer, not as soon as the session takes it in (other
/// messages overtake a running query; the barrier must not).
#[test]
fn synced_waits_for_a_running_query() {
    let mut f = fixture();
    let t = TerminalId::from(1);
    let (_, long) = long_search(t);
    assert!(f.out.query(long));
    assert!(f.out.sync(7));
    assert_eq!(f.queued(), 2, "the query and the sync, from the hand-over");
    let steps = std::cell::Cell::new(0);
    let mut step = |q: &mut Query, s: &TermState| {
        steps.set(steps.get() + 1);
        q.step(s)
    };
    let mut turns = 0;
    loop {
        assert!(f.session.turn_with(&mut step).expect("turn"));
        turns += 1;
        assert!(turns < 100, "the search never finished");
        if f.session.queries.is_empty() {
            break;
        }
    }
    assert!(steps.get() >= 2, "several chunks: {}", steps.get());
    assert_eq!(
        f.read(),
        ServerMsg::SearchResult {
            term: t.into(),
            request: 1,
            outcome: SearchOutcome::NotFound,
        },
        "the running search's answer first"
    );
    assert_eq!(f.read(), ServerMsg::Synced { id: 7 });
    assert_eq!(f.queued(), 0);
}

/// A query handed over for a terminal whose snapshot panicked is waiting when
/// the terminal exits: the session never reads it, so it is answered empty.
#[test]
fn a_query_waiting_on_a_panicked_terminal_is_not_read_after_its_exit() {
    let mut f = fixture();
    let t = TerminalId::from(1);
    let state = terminal(b"oops");
    f.session.stop_reading(t, "snapshot", &"boom");
    assert!(f.router.try_recv().is_ok(), "reported");
    f.hand_over(Query::new(t, Some(state.clone()), whole(&state), 100));

    f.session.forget(t);

    let mut step = |_: &mut Query, _: &TermState| -> Option<Answer> {
        panic!("read a terminal the session stopped reading")
    };
    f.session.query_step_with(&mut step).expect("step");
    assert_eq!(
        f.read(),
        ServerMsg::SelectedText {
            text: jetty_protocol::WireText::default()
        }
    );
    assert!(f.router.try_recv().is_err(), "no second report");
    assert!(f.session.panicked.is_empty(), "pruned and not re-added");
}

/// A close answers every query and `Sync` waiting in the line, in their
/// order and without a step (a running query empty, as a refused one), then
/// writes the last message.
#[test]
fn a_close_answers_every_waiting_query_and_sync_before_the_last_message() {
    let mut f = fixture();
    let (t, t2) = (TerminalId::from(1), TerminalId::from(2));
    let (state, long) = long_search(t);
    assert!(f.out.query(long));
    assert!(f.out.sync(7));
    let steps = std::cell::Cell::new(0);
    let mut step = |q: &mut Query, s: &TermState| {
        steps.set(steps.get() + 1);
        q.step(s)
    };
    assert!(f.session.turn_with(&mut step).expect("turn"));
    assert!(
        !f.session.queries.is_empty(),
        "the search needs more chunks"
    );
    // Refused by the router: no state.
    assert!(f.out.query(Query::new(t2, None, whole(&state), 100)));
    assert!(f.out.sync(8));
    f.out.close(ServerMsg::WindowClosed);

    let stepped = steps.get();
    let ended = f.session.turn_with(&mut step);
    assert!(
        matches!(&ended, Err(e) if e.kind() == io::ErrorKind::ConnectionAborted),
        "{ended:?}"
    );
    assert_eq!(steps.get(), stepped, "no step at the close");
    assert_eq!(
        f.read(),
        ServerMsg::SearchResult {
            term: t.into(),
            request: 1,
            outcome: SearchOutcome::Gone,
        }
    );
    assert_eq!(f.read(), ServerMsg::Synced { id: 7 });
    assert_eq!(
        f.read(),
        ServerMsg::SelectedText {
            text: jetty_protocol::WireText::default()
        }
    );
    assert_eq!(f.read(), ServerMsg::Synced { id: 8 });
    assert_eq!(f.read(), ServerMsg::WindowClosed);
    assert_eq!(f.queued(), 0, "every answer and Synced uncounted");
}

/// A close that arrives while a query waits for its terminal's lock answers
/// the query (empty) and the `Sync` behind it, then writes the last message,
/// without the lock.
#[test]
fn a_close_while_a_query_waits_for_its_lock_answers_it_first() {
    let mut f = fixture();
    let t = TerminalId::from(1);
    let state = terminal(b"x");
    f.hand_over(Query::new(t, Some(state.clone()), search(1), 100));
    // Stands in for a PTY reader holding the lock through a long batch.
    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    assert!(f.out.sync(3));
    f.out.close(ServerMsg::WindowClosed);
    let (returned, stepped) = std::thread::scope(|s| {
        let (done_tx, done) = bounded(1);
        let session = &mut f.session;
        let stepper = s.spawn(move || {
            let stepped = session.query_step_with(&mut Query::step);
            let _ = done_tx.send(());
            stepped
        });
        // Released before asserting, so a regression fails, not hangs.
        let returned = done.recv_timeout(Duration::from_secs(10)).is_ok();
        drop(guard);
        (returned, stepper.join().expect("stepper"))
    });
    assert!(returned, "the close waited for the lock");
    assert!(
        matches!(&stepped, Err(e) if e.kind() == io::ErrorKind::ConnectionAborted),
        "{stepped:?}"
    );
    let first = f.read();
    assert!(
        matches!(
            first,
            ServerMsg::SearchResult {
                request: 1,
                outcome: SearchOutcome::Gone,
                ..
            }
        ),
        "{first:?}"
    );
    assert_eq!(f.read(), ServerMsg::Synced { id: 3 });
    assert_eq!(f.read(), ServerMsg::WindowClosed);
}

/// A close that arrives while the session waits for a terminal's lock to
/// push its output (no query's step) answers the query and the `Sync` in the
/// line first, then writes the last message, without the lock.
#[test]
fn a_close_during_a_push_lock_wait_answers_what_waits_first() {
    let mut f = fixture();
    let t = TerminalId::from(1);
    let state = terminal(b"x");
    f.hand_over(Query::new(t, Some(state.clone()), search(1), 100));
    // Stands in for a PTY reader holding the lock through a long batch.
    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    assert!(f.out.sync(3));
    f.out.close(ServerMsg::WindowClosed);
    let (returned, waited) = std::thread::scope(|s| {
        let (done_tx, done) = bounded(1);
        let (session, state) = (&mut f.session, &state);
        let waiter = s.spawn(move || {
            let waited = lock_responsive(
                state,
                &mut session.stream,
                &session.out,
                &mut session.deferred,
                &mut session.queries,
                None,
            )
            .map(|g| g.is_some())
            .map_err(|e| e.kind());
            let _ = done_tx.send(());
            waited
        });
        // Released before asserting, so a regression fails, not hangs.
        let returned = done.recv_timeout(Duration::from_secs(10)).is_ok();
        drop(guard);
        (returned, waiter.join().expect("waiter"))
    });
    assert!(returned, "the close waited for the lock");
    assert_eq!(waited, Err(io::ErrorKind::ConnectionAborted));
    let first = f.read();
    assert!(
        matches!(
            first,
            ServerMsg::SearchResult {
                request: 1,
                outcome: SearchOutcome::Gone,
                ..
            }
        ),
        "{first:?}"
    );
    assert_eq!(f.read(), ServerMsg::Synced { id: 3 });
    assert_eq!(f.read(), ServerMsg::WindowClosed);
}

/// A close that hands the window off answers the waiting query and `Sync`
/// first, and ends with `HandedOff`.
#[test]
fn a_close_that_hands_off_answers_what_waits_before_handed_off() {
    let mut f = fixture();
    let state = terminal(b"x");
    f.hand_over(Query::new(TerminalId::from(1), Some(state), search(1), 100));
    assert!(f.out.sync(4));
    f.out.close(ServerMsg::HandedOff);
    let ended = f.session.turn_with(&mut Query::step);
    assert!(
        matches!(&ended, Err(e) if e.kind() == io::ErrorKind::ConnectionAborted),
        "{ended:?}"
    );
    let first = f.read();
    assert!(
        matches!(
            first,
            ServerMsg::SearchResult {
                request: 1,
                outcome: SearchOutcome::Gone,
                ..
            }
        ),
        "{first:?}"
    );
    assert_eq!(f.read(), ServerMsg::Synced { id: 4 });
    assert_eq!(f.read(), ServerMsg::HandedOff);
}

/// Adversarial: a close to a window that no longer reads ends the session
/// with the failed write's error, and does not panic.
#[test]
fn a_close_to_a_window_that_stopped_reading_ends_the_session() {
    let mut f = fixture();
    let state = terminal(b"x");
    f.hand_over(Query::new(TerminalId::from(1), Some(state), search(1), 100));
    drop(f.peer);
    f.out.close(ServerMsg::WindowClosed);
    let ended = f.session.turn_with(&mut Query::step);
    assert!(ended.is_err(), "{ended:?}");
}
