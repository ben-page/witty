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
