use super::*;

fn windows() -> (WindowId, WindowId) {
    (WindowId::from(1), WindowId::from(2))
}

#[test]
fn an_op_is_gone_once_another_window_has_the_terminal() {
    let (a, b) = windows();
    let turn = OpTurn::default();
    assert_eq!(turn.ready(a), Ready::Run, "no window had it yet");
    turn.held_by(a);
    assert_eq!((turn.ready(a), turn.ready(b)), (Ready::Run, Ready::Gone));
    turn.held_by(b);
    assert_eq!((turn.ready(a), turn.ready(b)), (Ready::Gone, Ready::Run));
    turn.held_by(a);
    assert_eq!((turn.ready(a), turn.ready(b)), (Ready::Run, Ready::Gone));
}

#[test]
fn every_op_waits_while_the_ops_are_paused() {
    let (a, b) = windows();
    let turn = OpTurn::default();
    turn.held_by(a);
    turn.pause();
    assert_eq!((turn.ready(a), turn.ready(b)), (Ready::Wait, Ready::Wait));
    turn.held_by(b);
    assert_eq!((turn.ready(a), turn.ready(b)), (Ready::Wait, Ready::Wait));
    turn.resume();
    assert_eq!((turn.ready(a), turn.ready(b)), (Ready::Gone, Ready::Run));
}

#[test]
fn a_later_resize_wins_whatever_order_they_run_in() {
    let (a, b) = windows();
    let turn = OpTurn::default();
    turn.held_by(a);
    let (first, second) = (turn.stamp_resize(), turn.stamp_resize());
    assert_eq!(
        (first, second),
        (1, 2),
        "one more per resize, in the order received"
    );
    assert_eq!(
        turn.resize_ready(second),
        Ready::Run,
        "window {b:?}'s, received last"
    );
    assert_eq!(
        turn.resize_ready(first),
        Ready::Gone,
        "window {a:?}'s would undo it"
    );

    // In the order received, both run: the second is the size left.
    let turn = OpTurn::default();
    let (first, second) = (turn.stamp_resize(), turn.stamp_resize());
    assert_eq!(
        (turn.resize_ready(first), turn.resize_ready(second)),
        (Ready::Run, Ready::Run)
    );
}

#[test]
fn a_resize_runs_for_a_window_without_the_turn() {
    let (a, b) = windows();
    let turn = OpTurn::default();
    turn.held_by(a);
    assert_eq!(turn.ready(b), Ready::Gone, "b has no turn");
    let seq = turn.stamp_resize();
    assert_eq!(turn.resize_ready(seq), Ready::Run);
}

#[test]
fn scrolls_keep_the_holders_turn() {
    let (a, b) = windows();
    let turn = OpTurn::default();
    turn.held_by(a);
    // A resize of another window, run, changes nothing for the scrolls.
    let seq = turn.stamp_resize();
    assert_eq!(turn.resize_ready(seq), Ready::Run);
    assert_eq!((turn.ready(a), turn.ready(b)), (Ready::Run, Ready::Gone));
}

#[test]
fn a_paused_resize_waits() {
    let turn = OpTurn::default();
    let (first, second) = (turn.stamp_resize(), turn.stamp_resize());
    turn.pause();
    assert_eq!(turn.resize_ready(second), Ready::Wait);
    turn.resume();
    // The wait did not count as a run of the second, which the first would undo.
    assert_eq!(turn.resize_ready(first), Ready::Run);
    assert_eq!(turn.resize_ready(second), Ready::Run);
}
