//! The upgrade's decisions that need no new server: what a window relaunches as, and what is dropped meanwhile.

use jetty_protocol::{ClientMsg, TerminalId};

use super::old::exe_of;
use super::*;

#[test]
fn the_new_client_must_be_a_utf8_path_the_wire_carries() {
    assert_eq!(
        exe_of(b"/opt/jetty/jetty".to_vec()).map(WirePath::into_string),
        Ok("/opt/jetty/jetty".to_owned())
    );
    assert!(exe_of(Vec::new()).is_err(), "empty");
    assert!(exe_of(vec![0xff, 0xfe]).is_err(), "not UTF-8");
    assert!(
        exe_of(vec![b'a'; jetty_protocol::MAX_ARG + 1]).is_err(),
        "over the cap"
    );
}

#[test]
fn only_sync_and_detach_pass_while_a_handoff_runs() {
    let (tx, _rx) = crossbeam_channel::unbounded();
    let mut t = Takeover::new(tx, None);
    let text = ClientMsg::Text {
        term: TerminalId(1),
        text: jetty_protocol::WireText::cut("x"),
    };
    assert!(!t.drops(&text), "idle: nothing is dropped");
    for state in [TakeoverState::Paused, TakeoverState::AwaitingReady] {
        t.state = state;
        assert!(t.drops(&text), "{state:?}");
        assert!(t.drops(&ClientMsg::NewTab { cwd_from: None }), "{state:?}");
        assert!(!t.drops(&ClientMsg::Sync { id: 1 }), "{state:?}");
        assert!(!t.drops(&ClientMsg::Detach), "{state:?}");
    }
}
