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
