//! A query waiting on a terminal that exited.

use super::*;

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

/// The exit comes while the query waits for its terminal's lock: the query is
/// answered empty, though its terminal's text is still there to read, and the
/// `Sync` behind it after that.
#[test]
fn a_query_whose_terminal_exits_while_it_waits_is_answered_empty() {
    let t = TerminalId::from(1);
    let state = terminal(b"text");
    let ask = whole(&state);
    let mut w = fixture().start();
    let guard = lock(&state);
    assert!(w.out.query(Query::new(t, Some(state.clone()), ask, 100)));
    assert!(w.out.sync(1));
    // Taken in, so the exit comes in the query's wait.
    w.reached();
    w.out.forget(t);
    w.reached();
    drop(guard);
    assert_eq!(
        w.read(),
        ServerMsg::SelectedText {
            text: jetty_protocol::WireText::default()
        }
    );
    assert_eq!(w.read(), ServerMsg::Synced { id: 1 });
    w.end();
}

/// A query handed over for a healthy terminal is waiting when the terminal exits: the session never steps it, so a
/// step that would panic never runs, the exited terminal is not marked panicked for good, and the query is answered
/// empty (#341).
#[test]
fn a_query_on_a_terminal_that_exited_is_never_stepped() {
    let mut f = fixture();
    let t = TerminalId::from(1);
    let state = terminal(b"text");
    f.hand_over(Query::new(t, Some(state.clone()), whole(&state), 100));

    f.session.forget(t);

    let mut step = |_: &mut Query, _: &TermState| -> Option<Answer> {
        panic!("stepped a query on a terminal that exited")
    };
    f.session.query_step_with(&mut step).expect("step");
    assert!(f.session.panicked.is_empty(), "not marked panicked");
    assert!(
        f.router.try_recv().is_err(),
        "nothing reported to the router"
    );
    assert_eq!(
        f.read(),
        ServerMsg::SelectedText {
            text: jetty_protocol::WireText::default()
        }
    );
}
