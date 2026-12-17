//! The keeper goes while an upgrade runs: the older server says so as at any other time, and the upgrade goes on.

use witty_protocol::CrashProtectionOffView::KeeperLost;
use witty_protocol::{AttachTo, ClientMsg, ServerMsg};

use super::{begin_handoff, reports};
use crate::router::RouterMsg;
use crate::router::takeover::{PeerEvent, TakeoverState};
use crate::router::test_support::{RouterHarness, config};

/// How many crash protection notices window `w` was sent since the last call.
fn told(h: &mut RouterHarness, w: u64) -> usize {
    let notice = ServerMsg::notice(KeeperLost.lines().join(" "));
    h.sent(w).iter().filter(|m| **m == notice).count()
}

fn lose_keeper(h: &mut RouterHarness) {
    let now = h.r.now;
    h.msg(RouterMsg::KeeperLost, now);
}

fn abort(h: &mut RouterHarness) {
    let now = h.r.now;
    h.msg(reports(PeerEvent::Failed("the keeper is gone".into())), now);
    assert_eq!(h.r.takeover.state, TakeoverState::Idle);
}

#[test]
fn an_open_window_is_told_during_the_upgrade_and_not_again_after_it() {
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    let _theirs = begin_handoff(&mut h, 3_600_000);

    lose_keeper(&mut h);
    assert_eq!(told(&mut h, 1), 1, "during the upgrade");
    assert_eq!(h.r.takeover.state, TakeoverState::Paused, "it goes on");

    abort(&mut h);
    assert_eq!(told(&mut h, 1), 0, "after the abort");
}

#[test]
fn a_window_that_waits_out_the_upgrade_is_told_as_it_attaches() {
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    let now = h.r.now;
    h.from(1, ClientMsg::Detach, now);
    let _theirs = begin_handoff(&mut h, 3_600_000);

    h.attach(2, AttachTo::Default);
    lose_keeper(&mut h);
    assert_eq!(told(&mut h, 2), 0, "it waits");

    abort(&mut h);
    assert_eq!(told(&mut h, 2), 1, "as it attaches");
}
