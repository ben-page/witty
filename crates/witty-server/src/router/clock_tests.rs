//! The router takes its time from the turn's reading, never from the clock (ADR-0052).

use witty_core::{MarkKind, ShellMark, TerminalId, WindowId};
use witty_protocol::AttachTo;
use witty_term::TermEvent;

use super::RouterMsg;
use super::test_support::{RouterHarness, capture_logs, config};

const WARNING: &str = "a terminal's events overflowed their caps";

/// More shell marks than a slot keeps (256), so the take overflows.
fn flood() -> Vec<TermEvent> {
    (0..300)
        .map(|i| {
            TermEvent::Shell(ShellMark {
                kind: MarkKind::CommandEnd { exit: Some(i) },
                nonce: None,
            })
        })
        .collect()
}

/// The overflow warning is paced by the turn's time: the clock does not move between turns the test runs back to
/// back, so only a later `Moment` can bring the second warning.
#[test]
fn an_overflow_warning_follows_the_turns_clock() {
    let mut h = RouterHarness::new(config());
    h.attach(
        1,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let t: TerminalId = h.r.connections.terms_of(WindowId::from(1))[0];
    let warned = |h: &mut RouterHarness, ms: u64| {
        h.r.terminals.pending().merge(t, flood());
        capture_logs(|| h.msg(RouterMsg::TermEvents(t), RouterHarness::at(ms))).contains(WARNING)
    };
    assert!(warned(&mut h, 0), "the first overflow warns at once");
    assert!(!warned(&mut h, 1_000), "1 s later is within the interval");
    assert!(warned(&mut h, 11_000), "11 s later is past it");
}
