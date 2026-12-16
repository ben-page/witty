//! An op whose turn it is not (`OpTurn`): its window lost the terminal.

use jetty_core::WindowId;
use jetty_protocol::ServerMsg;

use super::super::test_support::*;
use crate::router::test_support::capture_logs;
use crate::term_op::TermAct;

/// The op is dropped for a reason the log names, uncounted, and the `Sync` behind it is answered. The next op, of a
/// terminal the window has, runs.
#[test]
fn an_op_of_a_window_that_lost_the_terminal_is_dropped() {
    let mut f = fixture();
    let (lost, kept) = (Terminal::new(1), Terminal::new(2));
    lost.turn.held_by(WindowId::from(2));
    kept.turn.held_by(WindowId::from(1));
    f.hand_over_op(lost.op(TermAct::Resize { cols: 30, rows: 8 }));
    f.hand_over_sync(1);
    f.hand_over_op(kept.op(TermAct::Scroll(4)));
    f.hand_over_sync(2);
    let log = capture_logs(|| {
        f.session.run_ops().expect("pass");
    });
    assert_eq!((lost.size(), kept.offset()), (SIZE, 4));
    assert!(log.contains("another window has the terminal"), "{log}");
    assert_eq!(f.read(), ServerMsg::Synced { id: 1 });
    assert_eq!(f.read(), ServerMsg::Synced { id: 2 });
    assert_eq!(f.queued(), 0);
    assert_eq!(f.session.out.latest.queued_bytes(), 0, "bytes drift");
}
