//! Orphans the keeper hands the older server while its handoff runs (#604): held, then settled by how it ends.

use witty_core::TerminalId;
use witty_platform::SeqStream;
use witty_protocol::{AttachTo, ClientMsg};

use super::{begin_handoff, reports};
use crate::Orphan;
use crate::router::takeover::PeerEvent;
use crate::router::test_support::{
    KeeperCalls, LIVENESS, RouterHarness, config, late, orphan_keeper,
};
use crate::router::{RouterMsg, Turn, Wake};

/// A harness whose keeper keeps the terminals, with window 1 attached, in a handoff that goes on until the test ends
/// it, the new server's end of its channel, and what the keeper is asked.
fn handing_over() -> (RouterHarness, SeqStream, KeeperCalls) {
    let mut cfg = config();
    let calls = orphan_keeper(&mut cfg, &[]);
    let mut h = RouterHarness::new(cfg);
    h.r.take_orphans();
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let theirs = begin_handoff(&mut h, 3_600_000);
    (h, theirs, calls)
}

/// The keeper hands `orphan` over while the handoff runs: it is neither taken over nor closed.
fn comes_during_the_handoff(h: &mut RouterHarness, orphan: Orphan, calls: &KeeperCalls) {
    let id = orphan.id;
    let now = h.r.now;
    h.msg(RouterMsg::LateOrphan(orphan), now);
    assert!(h.r.takeover.handing_over(), "the handoff ended");
    assert!(h.r.terminals.get(id).is_none(), "taken over meanwhile");
    assert!(h.r.model.terminal(id).is_none(), "in the model meanwhile");
    assert_eq!(calls.closes(id), 0, "{:?}", calls.all());
}

/// The tabs of the workspace named "Recovered", each as its terminals; `None` without one.
fn recovered(h: &RouterHarness) -> Option<Vec<Vec<TerminalId>>> {
    let ws = h.r.model.workspaces().find(|w| w.name == "Recovered")?;
    Some(ws.tabs.iter().map(witty_core::Tab::terminals).collect())
}

fn failed() -> RouterMsg {
    reports(PeerEvent::Failed("the test says no".to_owned()))
}

/// An abort takes each held orphan over, as one that just came: the keeper counts it as this server's and would not
/// hand it over again.
#[test]
fn a_late_orphan_during_a_handoff_is_taken_over_after_an_abort() {
    let (mut h, _theirs, calls) = handing_over();
    let (nine, ten) = (TerminalId::from(9), TerminalId::from(10));
    let (orphan, _exit) = late(nine, 4009);
    comes_during_the_handoff(&mut h, orphan, &calls);
    let (orphan, _other_exit) = late(ten, 4010);
    comes_during_the_handoff(&mut h, orphan, &calls);

    let now = h.r.now;
    h.msg(failed(), now);

    assert_eq!(recovered(&h), Some(vec![vec![nine], vec![ten]]));
    for id in [nine, ten] {
        assert!(h.r.terminals.get(id).is_some(), "{id:?} is not held");
        assert_eq!(calls.closes(id), 0, "{:?}", calls.all());
    }
}

/// The held orphans are taken over in the abort's own turn, so before any command held with them is replayed.
#[test]
fn a_held_orphan_is_taken_over_before_the_held_commands_are_replayed() {
    let (mut h, _theirs, calls) = handing_over();
    let nine = TerminalId::from(9);
    let (orphan, _exit) = late(nine, 4009);
    comes_during_the_handoff(&mut h, orphan, &calls);
    let now = h.r.now;
    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    let specs = h.specs().len();

    let mut next_poll = h.next_poll;
    let _ =
        h.r.turn(Wake::Msg(failed()), now, &mut None, &mut next_poll);

    assert!(h.r.terminals.get(nine).is_some(), "not taken over yet");
    assert_eq!(h.specs().len(), specs, "the held command ran first");
    h.tick(now);
    assert_eq!(h.specs().len(), specs + 1, "the held command was lost");
}

/// A stop closes a held orphan in the keeper: no program may run unseen.
#[test]
fn a_late_orphan_during_a_handoff_is_closed_by_a_stop() {
    let (mut h, _theirs, calls) = handing_over();
    let nine = TerminalId::from(9);
    let (orphan, _exit) = late(nine, 4009);
    comes_during_the_handoff(&mut h, orphan, &calls);

    let mut next_poll = h.next_poll;
    let now = h.r.now;
    let turn = h.r.turn(Wake::Shutdown, now, &mut None, &mut next_poll);

    assert!(matches!(turn, Turn::Exit), "the stop did not exit");
    assert_eq!(calls.closes(nine), 1, "{:?}", calls.all());
    assert!(h.adopted().is_empty(), "taken over");
    assert!(h.r.model.terminal(nine).is_none(), "in the model");
}

/// On success the new server has the orphan, taken from the keeper with the rest: only the copies here go.
#[test]
fn a_late_orphan_during_a_handoff_is_left_to_the_new_server() {
    let (mut h, _theirs, calls) = handing_over();
    let nine = TerminalId::from(9);
    let (orphan, exit) = late(nine, 4009);
    comes_during_the_handoff(&mut h, orphan, &calls);
    assert!(exit.send(Some(0)).is_ok(), "the copies went too early");

    let now = h.r.now;
    h.msg(reports(PeerEvent::Ready { kept_layout: true }), now);

    assert!(h.r.takeover.handed_over(), "not handed over");
    assert_eq!(calls.closes(nine), 0, "{:?}", calls.all());
    assert!(h.adopted().is_empty(), "taken over");
    assert!(h.r.model.terminal(nine).is_none(), "in the model");
    assert!(exit.send(Some(0)).is_err(), "its copies are still held");
}

/// A held orphan whose program exits before the abort is taken over all the same, then ends with its exit code.
#[test]
fn a_late_orphan_that_exits_during_a_handoff_ends_after_the_abort() {
    let (mut h, _theirs, calls) = handing_over();
    let nine = TerminalId::from(9);
    let (orphan, exit) = late(nine, 4009);
    comes_during_the_handoff(&mut h, orphan, &calls);
    exit.send(Some(7)).expect("the receiver is held");

    // One turn, so that what the terminal then reports is read here.
    let mut next_poll = h.next_poll;
    let now = h.r.now;
    let _ =
        h.r.turn(Wake::Msg(failed()), now, &mut None, &mut next_poll);
    assert_eq!(recovered(&h), Some(vec![vec![nine]]), "not taken over");

    let ended = loop {
        match h.r.rx.recv_timeout(LIVENESS).expect("its exit") {
            RouterMsg::TermExited(t, code) if t == nine => break code,
            _ => {}
        }
    };
    assert_eq!(ended, Some(7));
    h.msg(RouterMsg::TermExited(nine, ended), now);
    assert!(h.r.terminals.get(nine).is_none(), "still held");
    assert!(h.r.model.terminal(nine).is_none(), "still in the model");
    assert_eq!(calls.closes(nine), 1, "{:?}", calls.all());
}

/// A handoff with no channel (`Takeover::set_paused`, a test's) that ends still settles what it held.
#[test]
fn a_held_orphan_outlives_a_handoff_with_no_channel() {
    let (mut h, _theirs, calls) = handing_over();
    h.r.takeover.current = None;
    let nine = TerminalId::from(9);
    let (orphan, _exit) = late(nine, 4009);
    comes_during_the_handoff(&mut h, orphan, &calls);

    h.r.abort_takeover("a test");

    assert_eq!(recovered(&h), Some(vec![vec![nine]]));
    assert_eq!(calls.closes(nine), 0, "{:?}", calls.all());
}
