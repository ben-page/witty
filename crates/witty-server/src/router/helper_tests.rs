//! #499: a window that names a session bus revives a tray helper that said
//! goodbye, even when the window is Overview-only, once a window with a
//! workspace has attached at some point (ADR-0045). #121: while a hand-started
//! tray is attached no helper is launched; once it leaves, the next window
//! launches. #624: the router tells the server's own helper's connection (it
//! sends its launch's token) from a hand-started tray's.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_core::WindowId;
use witty_protocol::{AttachTo, ClientMsg, ServerMsg, WireToken};

use super::RouterMsg;
use super::test_support::{RouterHarness, memory_link};
use crate::{HelperEnd, HelperExit, HelperLauncher, QueueBudget, ServerConfig};

/// The session bus the Overview-only window names.
const BUS: &str = "unix:path=/run/user/1000/bus";

/// What the launcher hands the test for one launch: its exit reporter, the session bus it was given and its token.
type Launch = (HelperExit, Option<String>, WireToken);

/// A launcher that hands each launch to the test.
struct Launcher(Sender<Launch>);

impl HelperLauncher for Launcher {
    fn launch(
        &self,
        exit: HelperExit,
        session_bus: Option<&str>,
        token: &WireToken,
    ) -> std::io::Result<()> {
        let _ = self
            .0
            .send((exit, session_bus.map(str::to_owned), token.clone()));
        Ok(())
    }
}

#[test]
fn the_router_fake_meets_the_launcher_contract() {
    let (tx, launches) = unbounded();
    crate::testing::helper::fake_launches(&Launcher(tx), || launches.try_recv().expect("launch"));
}

/// A router that wants the helper, and the launches it makes.
fn harness() -> (RouterHarness, Receiver<Launch>) {
    harness_with(|_| {})
}

/// As [`harness`], configured by `tweak` first.
fn harness_with(tweak: impl FnOnce(&mut ServerConfig)) -> (RouterHarness, Receiver<Launch>) {
    let (tx, launches) = unbounded();
    let mut cfg = ServerConfig::for_tests();
    cfg.helper = Some(Arc::new(Launcher(tx)));
    cfg.settings.helper_wanted = true;
    tweak(&mut cfg);
    (RouterHarness::new(cfg), launches)
}

/// Workspace window 1 attaches naming no bus and starts the helper. Returns the
/// harness, the launches, and that launch's exit reporter and token.
fn launched(
    h: (RouterHarness, Receiver<Launch>),
) -> (RouterHarness, Receiver<Launch>, HelperExit, WireToken) {
    let (mut h, launches) = h;
    attach_naming(&mut h, 1, AttachTo::Default, None);
    let (exit, _bus, token) = launches.try_recv().expect("window 1 starts the helper");
    assert!(launches.try_recv().is_err(), "one launch");
    (h, launches, exit, token)
}

/// The tray of launch `token`, or a hand-started one with `None`.
fn tray(token: Option<&WireToken>) -> AttachTo {
    AttachTo::Tray {
        launch_token: token.cloned(),
    }
}

fn failed() -> HelperEnd {
    HelperEnd::Failed {
        how: "signal: 11 (SIGSEGV)".into(),
    }
}

/// Window `n` attaches asking for `to` and naming `bus` as its session bus.
fn attach_naming(h: &mut RouterHarness, n: u64, to: AttachTo, bus: Option<&str>) {
    let (mut link, _inbox) = memory_link(
        witty_core::WindowId::from(n),
        to,
        QueueBudget::default(),
        Arc::new(AtomicUsize::new(0)),
    );
    link.session_bus = bus.map(str::to_owned);
    let now = h.r.now;
    h.msg(RouterMsg::Attach(link), now);
}

/// A workspace window (1) attaches naming no bus and leaves; the tray says
/// goodbye and the helper exits, with no launch after it. Returns the
/// harness and the launches.
fn goodbye_after_a_workspace_window() -> (RouterHarness, Receiver<Launch>) {
    let (mut h, launches) = harness();
    attach_naming(&mut h, 1, AttachTo::Default, None);
    let (exit, bus, token) = launches.try_recv().expect("window 1 starts the helper");
    assert_eq!(bus, None);
    assert!(launches.try_recv().is_err(), "one launch");
    h.from(1, ClientMsg::Detach, RouterHarness::at(10));
    attach_naming(
        &mut h,
        2,
        AttachTo::Tray {
            launch_token: Some(token),
        },
        None,
    );
    h.from(2, ClientMsg::Detach, RouterHarness::at(20));
    exit.ended(HelperEnd::Exited);
    h.tick(RouterHarness::at(30));
    assert!(
        launches.try_recv().is_err(),
        "a kept goodbye starts nothing"
    );
    (h, launches)
}

/// The window naming the bus is Overview-only (no workspace), yet it revives
/// the helper that said goodbye, and the helper is given that bus.
#[test]
fn an_overview_window_naming_a_bus_revives_a_helper_that_said_goodbye() {
    let (mut h, launches) = goodbye_after_a_workspace_window();
    attach_naming(&mut h, 3, AttachTo::Overview, Some(BUS));
    let (_exit, bus, _) = launches.try_recv().expect("the bus revives the helper");
    assert_eq!(bus.as_deref(), Some(BUS));
    assert!(launches.try_recv().is_err(), "one launch");
}

/// Adversarial: the same Overview-only window naming no bus revives nothing.
#[test]
fn an_overview_window_naming_no_bus_leaves_the_goodbye_kept() {
    let (mut h, launches) = goodbye_after_a_workspace_window();
    attach_naming(&mut h, 3, AttachTo::Overview, None);
    h.tick(RouterHarness::at(40));
    assert!(launches.try_recv().is_err(), "no bus, no revival");
}

/// #121: a tray attached by hand before the first workspace window serves, so
/// that window launches no second helper.
#[test]
fn a_tray_attached_before_the_first_workspace_window_stops_its_launch() {
    let (mut h, launches) = harness();
    attach_naming(&mut h, 1, AttachTo::Tray { launch_token: None }, Some(BUS));
    attach_naming(&mut h, 2, AttachTo::Default, Some(BUS));
    h.tick(RouterHarness::at(10));
    assert!(launches.try_recv().is_err(), "the attached tray serves");
}

/// A hand-started tray (1) serves while workspace window 2 attaches, then
/// leaves as `leave` makes it; its leaving launches nothing itself. Returns
/// the harness and the launches.
fn a_serving_tray_leaves(
    leave: impl FnOnce(&mut RouterHarness),
) -> (RouterHarness, Receiver<Launch>) {
    let (mut h, launches) = harness();
    attach_naming(&mut h, 1, AttachTo::Tray { launch_token: None }, None);
    attach_naming(&mut h, 2, AttachTo::Default, None);
    assert!(launches.try_recv().is_err(), "the attached tray serves");
    leave(&mut h);
    h.tick(RouterHarness::at(20));
    assert!(
        launches.try_recv().is_err(),
        "the tray leaving launches nothing itself"
    );
    (h, launches)
}

/// A hand-started tray's goodbye (`Detach`) is its own, not the server's
/// helper's: the next workspace window launches one, though it names no bus.
#[test]
fn after_the_tray_says_goodbye_the_next_workspace_window_launches_one() {
    let (mut h, launches) =
        a_serving_tray_leaves(|h| h.from(1, ClientMsg::Detach, RouterHarness::at(10)));
    attach_naming(&mut h, 3, AttachTo::Default, None);
    assert!(launches.try_recv().is_ok(), "window 3 launches one");
    assert!(launches.try_recv().is_err(), "one launch");
}

/// The tray's connection ends without a goodbye: the next workspace window
/// launches one.
#[test]
fn after_the_tray_hangs_up_the_next_workspace_window_launches_one() {
    let (mut h, launches) = a_serving_tray_leaves(|h| {
        h.msg(
            RouterMsg::ClientGone(witty_core::WindowId::from(1)),
            RouterHarness::at(10),
        );
    });
    attach_naming(&mut h, 3, AttachTo::Default, None);
    assert!(launches.try_recv().is_ok(), "window 3 launches one");
    assert!(launches.try_recv().is_err(), "one launch");
}

/// Adversarial: with no workspace window ever attached, an Overview-only
/// window naming a bus starts no helper.
#[test]
fn an_overview_window_naming_a_bus_starts_nothing_before_a_workspace_window() {
    let (mut h, launches) = harness();
    attach_naming(&mut h, 3, AttachTo::Overview, Some(BUS));
    h.tick(RouterHarness::at(10));
    assert!(launches.try_recv().is_err(), "no workspace window yet");
}

/// #624: a hand-started tray's goodbye is its own; the server's helper, which
/// said none, is started again by the next window though that window names no
/// bus.
#[test]
fn a_hand_started_trays_goodbye_does_not_stop_the_own_helper_starting_again() {
    let (mut h, launches, exit, _token) = launched(harness());
    attach_naming(&mut h, 2, tray(None), None);
    h.from(2, ClientMsg::Detach, RouterHarness::at(10));
    exit.ended(HelperEnd::Exited);
    h.tick(RouterHarness::at(20));
    assert!(
        launches.try_recv().is_err(),
        "a clean exit waits for a window"
    );
    attach_naming(&mut h, 3, AttachTo::Default, None);
    assert!(launches.try_recv().is_ok(), "window 3 starts the helper");
}

/// #624: a hand-started tray whose queue overflows is let go, and the server's
/// own helper owes no restart for it.
#[test]
fn a_hand_started_trays_overflow_owes_no_restart_of_the_own_helper() {
    let (mut h, launches, exit, _token) = launched(harness_with(|c| c.queue_budget.msgs = 32));
    h.attach(2, tray(None));
    for _ in 0..64 {
        h.r.connections
            .send(WindowId::from(2), ServerMsg::notice("filler"));
    }
    h.tick(RouterHarness::at(10));
    assert_eq!(h.cuts(2), 1, "the hand-started tray was let go");
    exit.ended(HelperEnd::Exited);
    h.tick(RouterHarness::at(20));
    assert!(launches.try_recv().is_err(), "no restart was owed");
}

/// #624: the server's own helper fails while the router still counts its
/// connection (the reaper may report the end first): it is started again at
/// once, and its connection leaving launches nothing more.
#[test]
fn the_own_helpers_failed_end_launches_at_once_while_its_connection_is_attached() {
    let (mut h, launches, exit, token) = launched(harness());
    attach_naming(&mut h, 2, tray(Some(&token)), None);
    exit.ended(failed());
    h.tick(RouterHarness::at(10));
    assert!(launches.try_recv().is_ok(), "started again at once");
    h.msg(
        RouterMsg::ClientGone(WindowId::from(2)),
        RouterHarness::at(20),
    );
    assert!(launches.try_recv().is_err(), "one launch");
}

/// #624: the server's own helper's connection has left, and the helper fails
/// while a hand-started tray is attached: that tray serves, so nothing is
/// launched, and its leaving launches nothing either.
#[test]
fn the_own_helper_failing_while_a_hand_started_tray_is_attached_launches_nothing() {
    let (mut h, launches, exit, token) = launched(harness());
    attach_naming(&mut h, 2, tray(Some(&token)), None);
    h.msg(
        RouterMsg::ClientGone(WindowId::from(2)),
        RouterHarness::at(10),
    );
    attach_naming(&mut h, 3, tray(None), None);
    exit.ended(failed());
    h.tick(RouterHarness::at(20));
    assert!(launches.try_recv().is_err(), "the hand-started tray serves");
    h.msg(
        RouterMsg::ClientGone(WindowId::from(3)),
        RouterHarness::at(30),
    );
    assert!(
        launches.try_recv().is_err(),
        "the hand-started tray leaving launches nothing"
    );
}
