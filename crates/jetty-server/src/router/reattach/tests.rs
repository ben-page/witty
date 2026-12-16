//! The wait for the relaunched windows, one router turn at a time.

use std::collections::BTreeSet;

use jetty_core::WorkspaceId;
use jetty_protocol::{
    AttachTo, ClientMsg, HandoffRequest, LaunchSpec, OverviewRequest, ServerMsg, WirePath,
    WireText, WireToken, WireVec,
};

use crate::router::RouterMsg;
use crate::router::test_support::{RouterHarness, config};

/// A router whose window 1 showed a workspace and left it detached, waiting for a window to come back to it as a
/// relaunched one does; and that workspace.
fn awaiting_one() -> (RouterHarness, WorkspaceId) {
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    let ws = h.r.connections.workspace_of(1.into()).expect("a workspace");
    h.from(1, ClientMsg::Detach, RouterHarness::at(0));
    h.r.begin_reattach(BTreeSet::from([ws]));
    (h, ws)
}

/// A plain launch in single window mode.
fn handoff() -> AttachTo {
    AttachTo::Handoff {
        request: HandoffRequest::Raise,
        activation_token: WireToken::try_new("tok").ok(),
    }
}

fn views(sent: &[ServerMsg]) -> Vec<WorkspaceId> {
    sent.iter()
        .filter_map(|m| match m {
            ServerMsg::Workspace(v) => Some(WorkspaceId::from(v.id.0)),
            _ => None,
        })
        .collect()
}

/// This server is itself upgraded while a plain attach waits: the waiting window is relaunched with the others, a
/// plain attach relaunches plain (and waits again) when the layout is kept, and it takes part in choosing the one
/// window that reopens on the Overview when it is not. A plain attach launched for a program no flag names is the
/// Overview.
#[test]
fn a_waiting_window_is_relaunched_when_this_server_hands_over() {
    let exe = WirePath::new("/opt/new/jetty").expect("a path");
    let (mut h, _) = awaiting_one();
    h.attach(2, AttachTo::Default);
    assert!(views(&h.sent(2)).is_empty(), "it waits");
    h.r.relaunch_windows(&exe, true);
    assert_eq!(h.relaunch_args(2), Some(Vec::new()), "plain, to wait again");
    assert!(h.r.reattach.is_none(), "nothing waits any more");

    let (mut h, _) = awaiting_one();
    let launch = LaunchSpec {
        command: WireVec::cut(vec![WireText::cut("launched-program")]),
        ..LaunchSpec::default()
    };
    h.attach_launching(2, AttachTo::Default, launch);
    h.r.relaunch_windows(&exe, true);
    assert_eq!(
        h.relaunch_args(2),
        Some(vec!["--overview".to_owned()]),
        "no flag names a program"
    );

    let (mut h, _) = awaiting_one();
    h.attach(2, AttachTo::Default);
    h.r.relaunch_windows(&exe, false);
    assert_eq!(
        h.relaunch_args(2),
        Some(vec!["--overview".to_owned()]),
        "the only window reopens"
    );
}

/// At the bound, a waiting attach launched for a program opens it in a new workspace, not the awaited one, and is
/// not asked to show the Overview; one launched for nothing opens the Overview.
#[test]
fn at_the_bound_a_waiting_launch_opens_a_new_workspace() {
    let (mut h, awaited) = awaiting_one();
    let launch = LaunchSpec {
        command: WireVec::cut(vec![WireText::cut("launched-program")]),
        ..LaunchSpec::default()
    };
    h.attach_launching(2, AttachTo::Default, launch);
    h.attach(3, AttachTo::Default);
    assert!(views(&h.sent(2)).is_empty(), "it waits");
    let started = h.specs().len();
    let bound = u64::try_from(h.r.intervals.reattach_wait.as_millis()).expect("ms");
    h.tick(RouterHarness::at(bound));

    let launched = h.sent(2);
    let shown = views(&launched);
    assert_eq!(shown.len(), 1, "{launched:?}");
    assert_ne!(shown[0], awaited, "it took the awaited workspace");
    assert!(
        !launched
            .iter()
            .any(|m| matches!(m, ServerMsg::OverviewRequest(_))),
        "{launched:?}"
    );
    let specs = h.specs();
    assert_eq!(specs.len(), started + 1, "one terminal started");
    let (_, spec) = specs.last().expect("a spec");
    assert!(format!("{spec:?}").contains("launched-program"), "{spec:?}");

    let plain = h.sent(3);
    assert!(views(&plain).is_empty(), "{plain:?}");
    assert!(
        plain.contains(&ServerMsg::OverviewRequest(OverviewRequest::Show)),
        "{plain:?}"
    );
}

/// A launch in single window mode with no window open waits as a plain attach does. The tray never does.
#[test]
fn a_launchs_handoff_waits_and_the_tray_does_not() {
    let (mut h, _) = awaiting_one();
    h.attach(2, handoff());
    h.attach(3, AttachTo::Tray { launch_token: None });
    assert_eq!(h.sent(2), [], "the handoff waits");
    assert!(
        h.r.connections.any(3.into()).is_some(),
        "the tray attached at once"
    );
    assert!(
        h.sent(3)
            .iter()
            .any(|m| matches!(m, ServerMsg::ClosedSessions(_))),
        "the tray was answered"
    );
}

/// Jetty's icon double-clicked just after an upgrade: both launches waited, and the window that came back carries them
/// out, so no second window opens.
#[test]
fn launches_that_waited_are_handed_to_the_window_that_came_back() {
    let (mut h, awaited) = awaiting_one();
    for launch in [2, 3] {
        h.attach(launch, handoff());
        h.from(
            launch,
            ClientMsg::WindowFocused { focused: true },
            RouterHarness::at(1),
        );
    }
    h.attach(4, AttachTo::Workspace(awaited.into()));
    for launch in [2, 3] {
        assert_eq!(h.sent(launch), [ServerMsg::HandedOff], "launch {launch}");
        assert!(h.r.connections.any(launch.into()).is_none());
    }
    let token = WireToken::try_new("tok").ok();
    let raises = h.sent(4).into_iter().filter(|m| {
        *m == ServerMsg::Raise {
            activation_token: token.clone(),
        }
    });
    assert_eq!(raises.count(), 2, "each with its launch's token");
    assert_eq!(h.r.connections.workspace_of(4.into()), Some(awaited));
}

/// The shell in the awaited workspace exits and no window is open: the first launch that waited opens the window, the
/// second is handed to it.
#[test]
fn launches_that_waited_for_no_window_open_one() {
    let (mut h, awaited) = awaiting_one();
    for launch in [2, 3] {
        h.attach(launch, handoff());
    }
    let shell = h.r.model.workspace(awaited).expect("live").terminals()[0];
    h.msg(RouterMsg::TermExited(shell, Some(0)), RouterHarness::at(1));
    assert_eq!(views(&h.sent(2)).len(), 1, "the first launch's window");
    assert_eq!(h.sent(3), [ServerMsg::HandedOff]);
}
