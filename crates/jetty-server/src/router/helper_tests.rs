//! #499: a window that names a session bus revives a tray helper that said
//! goodbye, even when the window is Overview-only, once a window with a
//! workspace has attached at some point (ADR-0045). #121: while a tray is
//! attached no helper is launched; once it leaves, the next window launches.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use crossbeam_channel::{Receiver, Sender, unbounded};
use jetty_protocol::{AttachTo, ClientMsg};

use super::RouterMsg;
use super::test_support::{RouterHarness, memory_link};
use crate::{HelperEnd, HelperExit, HelperLauncher, QueueBudget, ServerConfig};

/// The session bus the Overview-only window names.
const BUS: &str = "unix:path=/run/user/1000/bus";

/// A launcher that hands each launch's exit reporter, and the session bus it
/// was given, to the test.
struct Launcher(Sender<(HelperExit, Option<String>)>);

impl HelperLauncher for Launcher {
    fn launch(&self, exit: HelperExit, session_bus: Option<&str>) -> std::io::Result<()> {
        let _ = self.0.send((exit, session_bus.map(str::to_owned)));
        Ok(())
    }
}

/// A router that wants the helper, and the launches it makes.
fn harness() -> (RouterHarness, Receiver<(HelperExit, Option<String>)>) {
    let (tx, launches) = unbounded();
    let mut cfg = ServerConfig::for_tests();
    cfg.helper = Some(Arc::new(Launcher(tx)));
    cfg.settings.helper_wanted = true;
    (RouterHarness::new(cfg), launches)
}

/// Window `n` attaches asking for `to` and naming `bus` as its session bus.
fn attach_naming(h: &mut RouterHarness, n: u64, to: AttachTo, bus: Option<&str>) {
    let (mut link, _inbox) = memory_link(
        jetty_core::WindowId::from(n),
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
fn goodbye_after_a_workspace_window() -> (RouterHarness, Receiver<(HelperExit, Option<String>)>) {
    let (mut h, launches) = harness();
    attach_naming(&mut h, 1, AttachTo::Default, None);
    let (exit, bus) = launches.try_recv().expect("window 1 starts the helper");
    assert_eq!(bus, None);
    assert!(launches.try_recv().is_err(), "one launch");
    h.from(1, ClientMsg::Detach, RouterHarness::at(10));
    attach_naming(&mut h, 2, AttachTo::Tray { launch_token: None }, None);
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
    let (_exit, bus) = launches.try_recv().expect("the bus revives the helper");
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
) -> (RouterHarness, Receiver<(HelperExit, Option<String>)>) {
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

/// The tray says goodbye (`Detach`): kept as any goodbye is, so the next
/// workspace window launches one once it names a bus.
#[test]
fn after_the_tray_says_goodbye_the_next_workspace_window_naming_a_bus_launches_one() {
    let (mut h, launches) =
        a_serving_tray_leaves(|h| h.from(1, ClientMsg::Detach, RouterHarness::at(10)));
    attach_naming(&mut h, 3, AttachTo::Default, Some(BUS));
    let (_exit, bus) = launches.try_recv().expect("window 3 launches one");
    assert_eq!(bus.as_deref(), Some(BUS));
    assert!(launches.try_recv().is_err(), "one launch");
}

/// The tray's connection ends without a goodbye: the next workspace window
/// launches one.
#[test]
fn after_the_tray_hangs_up_the_next_workspace_window_launches_one() {
    let (mut h, launches) = a_serving_tray_leaves(|h| {
        h.msg(
            RouterMsg::ClientGone(jetty_core::WindowId::from(1)),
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
