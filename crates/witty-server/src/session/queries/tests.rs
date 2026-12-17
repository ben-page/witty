use std::time::{Duration, Instant};

use crossbeam_channel::bounded;
use witty_protocol::{SearchOutcome, ServerMsg};
use witty_term::EventBatch;
use witty_term::ports::SharedTerm;

use super::super::test_support::*;
use super::*;
use crate::router::RouterMsg;

mod exit;
mod spans;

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
            text: witty_protocol::WireText::default()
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
            text: witty_protocol::WireText::default()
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
    assert!(f.session.line.is_empty());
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
            text: witty_protocol::WireText::default()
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
    assert!(!f.session.line.is_empty(), "the query needs more chunks");
    assert_eq!(f.queued(), 1, "only the unanswered query is still counted");
    let mut turns = 1;
    while !f.session.line.is_empty() {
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
    assert!(!f.session.line.is_empty(), "the query needs more chunks");
    drop(f.out);
    assert!(!f.session.turn_with(&mut Query::step).expect("turn"));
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
        if f.session.line.is_empty() {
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
    assert!(!f.session.line.is_empty(), "the search needs more chunks");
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
            text: witty_protocol::WireText::default()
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
                &mut session.line,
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
