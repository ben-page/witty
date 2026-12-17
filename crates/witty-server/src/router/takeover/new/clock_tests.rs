//! An upgrade builds the terminals it takes over at the turn's time (ADR-0052).

use std::collections::BTreeMap;
use std::time::Duration;

use witty_core::TerminalId;

use crate::router::takeover::incoming::{LayoutIn, Received};
use crate::router::test_support::{RouterHarness, config, late};

/// A screen that begins a synchronized update holds the frame from the turn's `Moment`, an hour past the real clock
/// here, and not from a reading made while the terminal is built.
#[test]
fn a_terminal_taken_over_is_built_at_the_turns_time() {
    let mut h = RouterHarness::new(config());
    let id = TerminalId::from(7);
    let (orphan, _exit) = late(id, 4242);
    let now = RouterHarness::at(3_600_000);
    h.r.now = now;
    let received = Received {
        layout: LayoutIn::Disk(Err("no layouts".to_owned())),
        screens: BTreeMap::from([(id, b"\x1b[?2026h".to_vec())]),
        terminals: vec![orphan],
    };
    h.r.build_received(received);
    assert_eq!(
        h.terminal(id).shared().with(|s| s.sync_deadline()),
        Some(now.at + Duration::from_secs(1))
    );
}
