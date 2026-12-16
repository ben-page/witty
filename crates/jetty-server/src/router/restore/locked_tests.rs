//! A held command answered while another thread holds its terminal's lock.

use jetty_core::{TerminalId, WindowId};
use jetty_protocol::{AttachTo, ClientMsg};

use super::tests::{HELD, HeldLayout};
use crate::router::test_support::{RouterHarness, config, ends_while_locked};

#[test]
fn a_held_command_does_not_wait_for_a_locked_terminal() {
    let mut cfg = config();
    cfg.layouts = Box::new(HeldLayout);
    let mut h = RouterHarness::new(cfg);
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let t: TerminalId = h.r.connections.terms_of(WindowId::from(1))[0];
    let shell = h.terminal(t);
    // At its prompt, its line editor reading.
    shell.output(b"$ \x1b[?2004h");
    let now = RouterHarness::at(1);
    h.tick(now);
    let _ = shell.take_written();

    let ended = ends_while_locked(&shell, || {
        h.from(
            1,
            ClientMsg::AnswerHeld {
                term: t.into(),
                run: true,
            },
            now,
        );
    });

    assert!(ended, "the router waited for the terminal's lock");
    let typed = String::from_utf8(shell.take_written()).expect("utf-8 input");
    assert_eq!(typed, format!("\x1b[200~{HELD}\x1b[201~\r"));
}
