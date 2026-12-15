//! The wait for the relaunched windows, one router turn at a time.

use std::collections::BTreeSet;

use jetty_core::WorkspaceId;
use jetty_protocol::{
    AttachTo, ClientMsg, HandoffRequest, LaunchSpec, OverviewRequest, ServerMsg, WirePath,
    WireText, WireVec,
};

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

/// A launch in single window mode with no window open is a plain attach: it waits. The tray never does.
#[test]
fn a_handoff_turned_plain_waits_and_the_tray_does_not() {
    let (mut h, awaited) = awaiting_one();
    h.attach(
        2,
        AttachTo::Handoff {
            request: HandoffRequest::Raise,
            activation_token: None,
        },
    );
    h.attach(3, AttachTo::Tray { launch_token: None });
    assert!(views(&h.sent(2)).is_empty(), "the handoff waits");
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
    h.attach(4, AttachTo::Workspace(awaited.into()));
    let shown = views(&h.sent(2));
    assert_eq!(shown.len(), 1, "it ran once the window came back");
    assert_ne!(shown[0], awaited);
}
