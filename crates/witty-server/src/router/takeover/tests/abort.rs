//! What the new server hears when the older one ends the handoff before `Ready` (#671).

use std::time::Duration;

use crossbeam_channel::bounded;
use witty_core::WindowId;
use witty_platform::{SeqStream, recv_with_fds, try_send_with_fds, wait_readable};
use witty_protocol::handoff::{TAKEOVER_CHUNK, TAKEOVER_MAX_PACKET, decode};
use witty_protocol::{AttachTo, ClientMsg, HandoffRequest, ServerMsg};

pub(super) use witty_protocol::handoff::Takeover as Said;

use super::{begin_handoff, reports};
use crate::router::takeover::PeerEvent;
use crate::router::test_support::{LIVENESS, RouterHarness, config};
use crate::router::{Turn, Wake};
use crate::term_op::Ready;

/// Everything the new server's end `theirs` reads up to the channel's end, which must have come.
pub(super) fn heard(theirs: &SeqStream) -> Vec<Said> {
    let mut buf = vec![0; TAKEOVER_MAX_PACKET];
    let mut said = Vec::new();
    loop {
        assert!(
            wait_readable(theirs, Some(Duration::ZERO)).expect("wait"),
            "the channel was not shut down; read {said:?}"
        );
        match recv_with_fds(theirs, &mut buf, 0).expect("read") {
            (0, _) => return said,
            (n, _) => said.push(decode(&buf[..n]).expect("a message")),
        }
    }
}

/// A harness with window 1 attached, in a handoff, and the new server's end of its channel.
fn handing_over() -> (RouterHarness, SeqStream) {
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    let theirs = begin_handoff(&mut h, 3_600_000);
    (h, theirs)
}

fn stop(h: &mut RouterHarness) -> Turn {
    let (now, mut next_poll) = (h.r.now, h.next_poll);
    h.r.turn(Wake::Shutdown, now, &mut None, &mut next_poll)
}

/// A stop says `Abort` before it shuts the channel down: a new server that has said `Ready` would otherwise take the
/// closed channel and this process's exit for a lost `Released`, and serve on after the stop.
#[test]
fn a_stop_says_abort_before_the_channel_closes() {
    let (mut h, theirs) = handing_over();

    assert!(matches!(stop(&mut h), Turn::Exit), "the stop did not exit");

    let heard = heard(&theirs);
    assert!(
        matches!(&heard[..], [Said::Abort { reason }] if reason.as_str() == "the old server was asked to stop"),
        "{heard:?}"
    );
}

/// The second request hears that it was refused, and the upgrade under way goes on.
#[test]
fn an_upgrade_asked_for_while_one_runs_is_told_so() {
    let (mut h, theirs) = handing_over();
    h.sent(1);
    let (ours, second) = witty_platform::seq_pair().expect("a channel");
    h.r.begin_takeover(b"/opt/witty/witty".to_vec(), ours);

    let heard = heard(&second);
    assert!(
        matches!(&heard[..], [Said::Abort { reason }] if reason.as_str().contains("another upgrade")),
        "{heard:?}"
    );
    assert!(h.sent(1).is_empty(), "the windows are told nothing");
    assert!(h.r.takeover.current.is_some());
    drop(theirs);
}

/// The router never waits for the new server to read: with the channel full, as while the state part goes to a server
/// that stopped reading, the stop goes on without its `Abort`. Such a server has not said `Ready`, so the closed
/// channel is a failure to it.
#[test]
fn a_stop_does_not_wait_on_a_full_channel() {
    let (mut h, theirs) = handing_over();
    let ours = std::sync::Arc::clone(&h.r.takeover.current.as_ref().expect("a handoff").channel);
    let chunk = vec![7; TAKEOVER_CHUNK];
    let full = (0..1_000_000).any(|_| !try_send_with_fds(&ours, &chunk, &[]).expect("send"));
    assert!(full, "the channel never filled");
    // What a whole chunk no longer fits may still take a short message.
    while try_send_with_fds(&ours, b"x", &[]).expect("send") {}

    // On its own thread: a stop that waited would hang the test.
    let (done, stopped) = bounded(1);
    std::thread::spawn(move || {
        let exited = matches!(stop(&mut h), Turn::Exit);
        let _ = done.send(exited);
    });
    assert_eq!(stopped.recv_timeout(LIVENESS), Ok(true), "the stop waited");
    drop(theirs);
}

/// Witty's icon double-clicked in single window mode while an upgrade runs, no window being open: both launches wait,
/// and once it aborts the first shows its window and the second is handed off to it.
#[test]
fn of_two_launches_held_by_an_upgrade_that_aborts_one_opens_a_window() {
    let (mut h, _theirs) = handing_over();
    let now = h.r.now;
    h.from(1, ClientMsg::Detach, now);
    let launch = AttachTo::Handoff {
        request: HandoffRequest::Raise,
        activation_token: None,
    };
    for w in [2, 3] {
        h.attach(w, launch.clone());
        assert!(h.sent(w).is_empty(), "window {w} did not wait");
    }

    h.msg(reports(PeerEvent::Failed("no answer".into())), now);

    assert!(h.r.connections.shows(2.into()).is_some());
    assert!(h.sent(3).contains(&ServerMsg::HandedOff));
    assert_eq!(
        h.r.connections.single_window_target(false),
        Some(2.into()),
        "the tray does not switch the first launch's window"
    );
}

/// However a handoff ends short of `Ready`, a scroll or resize that waited may run again, and its window is sent a
/// message by then: its session may be asleep over the op. This checks the resume alone, on a handoff the test sets up and
/// an op it pauses itself: that a real request pauses the ops is `tests/upgrade/ops.rs`'s.
#[test]
fn every_end_of_a_handoff_lets_the_ops_run_and_tells_the_window() {
    type End = fn(&mut RouterHarness);
    let ends: [(&str, End); 3] = [
        ("the new server gave up", |h| {
            let now = h.r.now;
            h.msg(reports(PeerEvent::Failed("no".to_owned())), now);
        }),
        ("its bound passed", |h| {
            h.tick(RouterHarness::at(3_600_000));
        }),
        ("a stop", |h| {
            let _ = stop(h);
        }),
    ];
    for (what, end) in ends {
        let mut h = RouterHarness::new(config());
        h.attach(1, AttachTo::Default);
        let t = h.r.connections.terms_of(WindowId::from(1))[0];
        let resize = ClientMsg::Resize {
            term: t.into(),
            cols: 100,
            rows: 40,
            cell_px: None,
        };
        let now = h.r.now;
        h.from(1, resize, now);
        let op = h.ops(1).pop().expect("an op");
        let _theirs = begin_handoff(&mut h, 3_600_000);
        h.r.terminals.pause_ops();
        assert_eq!(op.ready(), Ready::Wait);
        let _ = h.sent(1);

        end(&mut h);

        assert_eq!(op.ready(), Ready::Run, "{what}");
        let sent = h.sent(1);
        assert!(
            sent.iter()
                .any(|m| matches!(m, ServerMsg::UpgradeAborted { .. })),
            "{what}: {sent:?}"
        );
    }
}
