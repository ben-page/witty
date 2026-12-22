//! An op whose turn it is not (`OpTurn`): a scroll whose window lost the terminal, or an upgrade holds it.

use witty_core::{TerminalId, WindowId};
use witty_protocol::ServerMsg;

use super::super::test_support::*;
use super::Pass;
use crate::client::Shown;
use crate::query::Query;
use crate::router::test_support::capture_logs;
use crate::term_op::TermAct;

/// The scroll is dropped for a reason the log names, uncounted, and the `Sync` behind it is answered. The next op, of a
/// terminal the window has, runs.
#[test]
fn a_scroll_of_a_window_that_lost_the_terminal_is_dropped() {
    let mut f = fixture();
    let (lost, kept) = (Terminal::new(1), Terminal::new(2));
    lost.turn.held_by(WindowId::from(2));
    kept.turn.held_by(WindowId::from(1));
    f.hand_over_op(lost.op(TermAct::Scroll(3)));
    f.hand_over_sync(1);
    f.hand_over_op(kept.op(TermAct::Scroll(4)));
    f.hand_over_sync(2);
    let log = capture_logs(|| {
        f.session.run_ops().expect("pass");
    });
    assert_eq!((lost.offset(), kept.offset()), (0, 4));
    assert!(log.contains("another window has the terminal"), "{log}");
    assert_eq!(f.read(), ServerMsg::Synced { id: 1 });
    assert_eq!(f.read(), ServerMsg::Synced { id: 2 });
    assert_eq!(f.queued(), 0);
    assert_eq!(f.session.out.latest.queued_bytes(), 0, "bytes drift");
}

/// A resize of a window without the terminal's turn runs (it may preview the terminal). One received before a resize
/// that already ran is dropped, for a reason the log names, even from the same window.
#[test]
fn a_resize_runs_without_the_turn_unless_a_later_one_ran() {
    let mut f = fixture();
    let t = Terminal::new(1);
    t.turn.held_by(WindowId::from(2));
    let earlier = t.op(TermAct::Resize {
        cols: 30,
        rows: 8,
        cell_px: None,
    });
    let later = t.op(TermAct::Resize {
        cols: 25,
        rows: 6,
        cell_px: None,
    });
    f.hand_over_op(later);
    f.session.run_ops().expect("pass");
    assert_eq!(t.size(), (25, 6), "window 1 lacks the turn");
    f.hand_over_op(earlier);
    let log = capture_logs(|| {
        f.session.run_ops().expect("pass");
    });
    assert_eq!((t.size(), f.queued()), ((25, 6), 0));
    assert!(log.contains("a resize received later already ran"), "{log}");
}

/// Sends a notice, which wakes the session, and returns the one other message it writes. The session may have seen the end
/// of the hold before the notice, so either is first.
fn woken(w: &mut Running) -> ServerMsg {
    let notice = ServerMsg::notice("woken");
    assert!(w.out.msg(notice.clone()));
    let (first, second) = (w.read(), w.read());
    if first == notice {
        return second;
    }
    assert_eq!(second, notice);
    first
}

const RESIZE: TermAct = TermAct::Resize {
    cols: 30,
    rows: 8,
    cell_px: None,
};

/// With the first op held the session does nothing until its next event: a round takes in one message, where a round
/// that cannot sleep takes in all that came, and looks at the first op once, not once per op that waits. The message
/// that follows the end of the hold wakes it, and the ops run in order.
#[test]
fn a_held_op_leaves_the_session_asleep_until_a_message_follows_the_resume() {
    let mut f = fixture();
    let t = Terminal::new(1);
    t.turn.pause();
    f.hand_over_op(t.op(RESIZE));
    f.hand_over_op(t.op(TermAct::Scroll(4)));
    f.hand_over_op(t.op(TermAct::Scroll(-1)));
    f.hand_over_sync(1);
    let notices = [1, 2].map(|n| ServerMsg::notice(format!("{n}")));
    for n in &notices {
        assert!(f.out.msg(n.clone()));
    }
    for left in [1, 0] {
        assert!(f.session.round().expect("round"));
        assert_eq!(f.session.out.rx.len(), left, "messages left after a round");
        assert_eq!(t.turn.asked(), 2 - left, "looks at the ops");
    }
    assert_eq!([f.read(), f.read()], notices);

    // Nothing is queued now: each round ends only with a message.
    let mut w = f.start();
    w.reached();
    w.reached();
    let asked = t.turn.asked();
    let held = (t.offset(), t.size());
    t.turn.resume();
    let done = woken(&mut w);

    // Two rounds here, one as the session started, and one after each of the two messages.
    assert!(asked <= 5, "{asked} looks: the session does not sleep");
    assert_eq!(held, (0, SIZE), "an op ran while held");
    assert_eq!(done, ServerMsg::Synced { id: 1 });
    assert_eq!((t.offset(), t.size()), (3, (30, 8)));
    w.end();
}

/// A search handed over before the op is stepped to its answer; a query behind the op is not, though nothing else is
/// left to do.
#[test]
fn a_query_ahead_of_a_held_op_is_answered_and_one_behind_it_waits() {
    let mut f = fixture();
    let t = Terminal::new(1);
    let (_searched, long) = long_search(TerminalId::from(2));
    t.turn.pause();
    f.hand_over(long);
    f.hand_over_op(t.op(TermAct::Scroll(4)));
    let ask = whole(&t.state);
    f.hand_over(Query::new(t.id, Some(t.state.clone()), ask, usize::MAX));
    let mut w = f.start();
    let first = w.read();
    w.reached();
    t.turn.resume();
    let second = woken(&mut w);
    // An answer is uncounted once it is written, so maybe after it was read here.
    w.sync();

    assert!(
        matches!(first, ServerMsg::SearchResult { request: 1, .. }),
        "{first:?}"
    );
    assert!(
        matches!(&second, ServerMsg::SelectedText { text } if text.contains("line 0")),
        "{second:?}"
    );
    assert_eq!(t.offset(), 4);
    w.end();
}

#[test]
fn a_held_op_does_not_hold_up_a_push() {
    let (t, shown) = (Terminal::new(1), Terminal::new(2));
    let mut w = fixture().start();
    t.turn.pause();
    assert!(w.out.op(t.op(TermAct::Scroll(4))));
    w.reached();
    assert!(w.out.show(vec![Shown {
        id: shown.id,
        state: shown.state.clone(),
    }]));
    let update = w.read();
    assert!(
        matches!(&update, ServerMsg::TermUpdate(u) if u.term == shown.id.into()),
        "{update:?}"
    );
    assert_eq!(t.offset(), 0);
    t.turn.resume();
    w.sync();
    assert_eq!(t.offset(), 4);
    w.end();
}

/// The window may have the terminal again by the time the ops run, so nothing is dropped before.
#[test]
fn an_op_held_while_its_window_lost_the_terminal_waits_for_the_end_of_the_hold() {
    let (one, two) = (WindowId::from(1), WindowId::from(2));
    for (has_it, offset) in [(one, 4), (two, 0)] {
        let mut f = fixture();
        let t = Terminal::new(1);
        t.turn.held_by(one);
        t.turn.pause();
        f.hand_over_op(t.op(TermAct::Scroll(4)));
        t.turn.held_by(two);
        assert_eq!(f.session.run_ops().expect("pass"), Pass::Held);
        assert_eq!(f.queued(), 1, "the op was dropped while held");
        t.turn.held_by(has_it);
        t.turn.resume();
        assert_eq!(f.session.run_ops().expect("pass"), Pass::Done);
        assert_eq!((t.offset(), f.queued()), (offset, 0), "{has_it:?}");
    }
}

/// The router lets go of a terminal that ends during the hold, so nothing ends the hold of its ops: they do not wait for
/// that.
#[test]
fn an_op_held_on_a_terminal_that_ends_is_skipped() {
    let t = Terminal::new(1);
    let mut w = fixture().start();
    t.turn.pause();
    assert!(w.out.op(t.op(TermAct::Scroll(4))));
    assert!(w.out.sync(1));
    w.reached();
    w.out.forget(t.id);
    assert_eq!(w.read(), ServerMsg::Synced { id: 1 });
    assert_eq!(t.offset(), 0);
    w.end();
}

/// A resize that runs is logged with its terminal, window, place in the order received and size, so a check can
/// read from the log which resizes applied.
#[test]
fn a_resize_that_runs_is_logged() {
    let mut f = fixture();
    let t = Terminal::new(1);
    f.hand_over_op(t.op(TermAct::Resize {
        cols: 30,
        rows: 8,
        cell_px: None,
    }));
    let log = capture_logs(|| {
        f.session.run_ops().expect("pass");
    });
    assert_eq!(t.size(), (30, 8));
    let line = log
        .lines()
        .find(|l| l.contains("resized"))
        .unwrap_or_else(|| panic!("no resize logged: {log}"));
    for field in ["terminal=1", "window=1", "seq=", "cols=30", "rows=8"] {
        assert!(line.contains(field), "{field} in {line}");
    }
}
