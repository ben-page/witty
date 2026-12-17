//! A push reads the clock once: every terminal it snapshots gets the same time.

use std::time::{Duration, Instant};

use witty_core::TerminalId;
use witty_protocol::Pos;
use witty_term::TermState;
use witty_term::ports::{SharedTerm, TermGuard};

use super::*;
use crate::client::Shown;
use crate::session::test_support::fixture;

#[test]
fn every_terminal_of_a_push_gets_one_now() {
    let mut f = fixture();
    let shown = |n: u64| Shown {
        id: TerminalId::from(n),
        state: SharedTerm::new(TermState::new(10, 3, 0)),
    };
    f.session.show(vec![shown(1), shown(2)]);
    let epoch = f.session.epoch;
    let mut seen = Vec::new();
    f.session
        .push_with(
            Duration::from_secs(3),
            &mut |g: TermGuard<'_>,
                  id: TerminalId,
                  full: (&mut bool, &mut Option<u64>, bool, &[Pos]),
                  seq: u64,
                  now: Instant,
                  s: &mut Scratch| {
                seen.push(now);
                snapshot(g, id, full, seq, now, s)
            },
        )
        .expect("push");
    assert_eq!(
        seen,
        [epoch + Duration::from_secs(3); 2],
        "both terminals are snapshotted at the epoch plus the push's now"
    );
}
