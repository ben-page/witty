//! The published input modes of a terminal on a real PTY.
#![allow(clippy::expect_used)]

mod common;

use std::time::Duration;

use common::{start, wait_until};

#[test]
fn input_modes_follow_the_program() {
    // The program asks for bracketed paste once it is told to, then waits.
    let h = start(&["sh", "-c", r"read go; printf '\033[?2004h'; read stay"]);
    assert!(!h.io.shared().input_modes().bracketed_paste());
    h.io.write(b"\n".to_vec());
    wait_until("bracketed paste", Duration::from_secs(10), || {
        h.io.shared().input_modes().bracketed_paste()
    });
    h.io.kill();
}
