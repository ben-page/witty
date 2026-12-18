//! Which window a launch's handoff or the tray switches (ADR-0031): only the one used most recently, and only in
//! single window mode by its own word.

use std::collections::BTreeSet;

use witty_core::{TerminalId, WorkspaceId};
use witty_protocol::{
    AttachTo, ClientMsg, ClientPrefs, HandoffRequest, OverviewRequest, ServerMsg, WindowModeView,
};

use crate::router::Router;
use crate::router::test_support::{RouterHarness, config};

/// The tray helper's connection.
pub(super) const TRAY: u64 = 50;

/// The launch whose handoff a test watches.
const LAUNCH: u64 = 60;

/// Asks for a new workspace.
pub(super) const NEW: AttachTo = AttachTo::NewWorkspace {
    cwd_from: None,
    name: None,
};

/// A launch's handoff asking for `request`.
fn handoff(request: HandoffRequest) -> AttachTo {
    AttachTo::Handoff {
        request,
        activation_token: None,
    }
}

/// The workspace window `n` shows, if it shows one.
pub(super) fn shown(r: &Router, n: u64) -> Option<WorkspaceId> {
    r.connections.workspace_of(n.into())
}

/// Window `n` says its mode, and auto workspace per repo off.
pub(super) fn says(h: &mut RouterHarness, n: u64, window_mode: WindowModeView) {
    let prefs = ClientPrefs {
        window_mode,
        auto_workspace_per_repo: false,
    };
    h.from(n, ClientMsg::SetPrefs(prefs), RouterHarness::at(0));
}

/// Window `n` gains focus `ms` after the start.
pub(super) fn focuses(h: &mut RouterHarness, n: u64, ms: u64) {
    let focused = ClientMsg::WindowFocused { focused: true };
    h.from(n, focused, RouterHarness::at(ms));
}

/// A detached workspace, and its terminal.
pub(super) fn detached(h: &mut RouterHarness) -> (WorkspaceId, TerminalId) {
    const MAKER: u64 = 40;
    h.attach(MAKER, NEW);
    let ws = shown(&h.r, MAKER).expect("a workspace");
    let t = h.r.connections.terms_of(MAKER.into())[0];
    let now = h.r.now;
    h.from(MAKER, ClientMsg::Detach, now);
    (ws, t)
}

/// The tray attaches and reveals terminal `t`: what it was sent for that.
fn tray_reveals(h: &mut RouterHarness, t: TerminalId) -> Vec<ServerMsg> {
    h.attach(TRAY, AttachTo::Tray { launch_token: None });
    h.sent(TRAY);
    let reveal = ClientMsg::Reveal {
        term: t.into(),
        activation_token: None,
    };
    let now = h.r.now;
    h.from(TRAY, reveal, now);
    h.sent(TRAY)
}

/// The workspaces `sent` asks a window to be opened for.
pub(super) fn opened(sent: &[ServerMsg]) -> Vec<WorkspaceId> {
    sent.iter()
        .filter_map(|m| match m {
            ServerMsg::OpenWindow { workspace } => Some((*workspace).into()),
            _ => None,
        })
        .collect()
}

pub(super) fn raised(sent: &[ServerMsg]) -> bool {
    sent.iter().any(|m| matches!(m, ServerMsg::Raise { .. }))
}

/// Windows 1 and 2 in single window mode, 2 used last; then each says the mode given. And a detached workspace, with
/// its terminal. What the windows were sent so far is taken.
fn two_windows(
    first: WindowModeView,
    second: WindowModeView,
) -> (RouterHarness, WorkspaceId, TerminalId) {
    let mut h = RouterHarness::new(config());
    for n in [1, 2] {
        h.attach(n, NEW);
        says(&mut h, n, WindowModeView::Single);
        focuses(&mut h, n, n);
    }
    let (ws, t) = detached(&mut h);
    says(&mut h, 1, first);
    says(&mut h, 2, second);
    h.sent(1);
    h.sent(2);
    (h, ws, t)
}

/// What a launch may ask for, `ws` being a detached workspace.
fn requests(ws: WorkspaceId) -> [HandoffRequest; 3] {
    [
        HandoffRequest::Raise,
        HandoffRequest::NewWorkspace { cwd_from: None },
        HandoffRequest::Workspace(ws.into()),
    ]
}

/// The mode is changed live, and the window used last is back in window mode before the other has said so: the tray
/// opens a window and a launch shows its own.
#[test]
fn a_window_back_in_window_mode_is_not_switched() {
    let state = || two_windows(WindowModeView::Single, WindowModeView::Window);
    let (mut h, ws, t) = state();
    let own = shown(&h.r, 2);
    let tray = tray_reveals(&mut h, t);
    assert_eq!(opened(&tray), [ws], "{tray:?}");
    assert_eq!(shown(&h.r, 2), own, "the tray switched window 2");

    for request in requests(ws) {
        let (mut h, ..) = state();
        let own = [shown(&h.r, 1), shown(&h.r, 2)];
        h.attach(LAUNCH, handoff(request));
        let launch = h.sent(LAUNCH);
        assert!(!launch.contains(&ServerMsg::HandedOff), "{request:?}");
        let got = shown(&h.r, LAUNCH).expect("the launch shows a workspace");
        // The most recently detached one for a plain launch, as outside single window mode.
        let new = matches!(request, HandoffRequest::NewWorkspace { .. });
        assert_eq!(got != ws, new, "{request:?}");
        assert_eq!([shown(&h.r, 1), shown(&h.r, 2)], own, "{request:?}");
        assert!(!raised(&h.sent(1)) && !raised(&h.sent(2)), "{request:?}");
    }
}

/// The other way round: only the window used last matters, not that another is in window mode.
#[test]
fn a_window_in_single_window_mode_is_switched_though_another_is_not() {
    let state = || two_windows(WindowModeView::Window, WindowModeView::Single);
    let (mut h, ws, t) = state();
    let tray = tray_reveals(&mut h, t);
    assert_eq!(opened(&tray), [], "{tray:?}");
    assert_eq!(shown(&h.r, 2), Some(ws));
    assert!(raised(&h.sent(2)));

    for request in requests(ws) {
        let (mut h, ..) = state();
        let own = shown(&h.r, 2);
        h.attach(LAUNCH, handoff(request));
        assert!(
            h.sent(LAUNCH).contains(&ServerMsg::HandedOff),
            "{request:?}"
        );
        assert!(raised(&h.sent(2)), "{request:?}");
        let switched = !matches!(request, HandoffRequest::Raise);
        assert_eq!(shown(&h.r, 2) != own, switched, "{request:?}");
    }
}

/// Witty's icon double-clicked: the first launch's window has not sent its settings yet when the second asks, and
/// still there is one window. The tray goes to it too.
#[test]
fn a_second_launch_before_the_first_window_says_its_mode_is_handed_off() {
    let mut h = RouterHarness::new(config());
    h.attach(1, handoff(HandoffRequest::Raise));
    assert!(shown(&h.r, 1).is_some(), "the first launch shows a window");
    assert!(
        !h.r.auto_on(1.into()),
        "auto workspace per repo stays off until the window turns it on"
    );
    h.attach(LAUNCH, handoff(HandoffRequest::Raise));
    assert!(h.sent(LAUNCH).contains(&ServerMsg::HandedOff));
    assert!(raised(&h.sent(1)));

    let (ws, t) = detached(&mut h);
    let tray = tray_reveals(&mut h, t);
    assert_eq!(opened(&tray), [], "{tray:?}");
    assert_eq!(shown(&h.r, 1), Some(ws));

    // Once it says window mode, that counts.
    says(&mut h, 1, WindowModeView::Window);
    let (other, t) = detached(&mut h);
    let tray = tray_reveals(&mut h, t);
    assert_eq!(opened(&tray), [other], "{tray:?}");
    assert_eq!(shown(&h.r, 1), Some(ws));
}

/// A window that attached another way and has not said its mode: a launch, which read single window mode from the
/// settings, is handed to it; the tray, which read nothing, opens a window.
#[test]
fn a_window_that_has_not_said_its_mode_takes_a_launch_but_not_the_tray() {
    for attach in [NEW, AttachTo::Overview] {
        let mut h = RouterHarness::new(config());
        h.attach(1, attach.clone());
        let (ws, t) = detached(&mut h);
        let tray = tray_reveals(&mut h, t);
        assert_eq!(opened(&tray), [ws], "{attach:?}: {tray:?}");
        assert_ne!(shown(&h.r, 1), Some(ws), "{attach:?}");

        h.attach(LAUNCH, handoff(HandoffRequest::Workspace(ws.into())));
        assert!(h.sent(LAUNCH).contains(&ServerMsg::HandedOff), "{attach:?}");
        assert_eq!(shown(&h.r, 1), Some(ws), "{attach:?}");
    }
}

/// A launch for a workspace a window shows raises that window, whatever its mode: nothing is switched, and the launch
/// could not show it itself.
#[test]
fn a_launch_for_a_workspace_shown_in_window_mode_raises_its_window() {
    let (mut h, ..) = two_windows(WindowModeView::Window, WindowModeView::Window);
    let own = [shown(&h.r, 1), shown(&h.r, 2)];
    let ws = own[0].expect("a workspace");
    h.attach(LAUNCH, handoff(HandoffRequest::Workspace(ws.into())));
    assert!(h.sent(LAUNCH).contains(&ServerMsg::HandedOff));
    assert!(raised(&h.sent(1)));
    assert!(!raised(&h.sent(2)));
    assert_eq!([shown(&h.r, 1), shown(&h.r, 2)], own);
}

/// A launch that waited for the relaunched windows still counts as in single window mode once it attaches: with a
/// workspace when they came back and the window used last is in window mode, as an Overview window when they did not.
#[test]
fn a_launch_that_waited_for_the_relaunched_windows_starts_in_single_window_mode() {
    for returned in [true, false] {
        let mut h = RouterHarness::new(config());
        let bound = u64::try_from(h.r.intervals.reattach_wait.as_millis()).expect("ms");
        let (awaited, _) = detached(&mut h);
        if returned {
            h.attach(3, NEW);
            says(&mut h, 3, WindowModeView::Window);
            focuses(&mut h, 3, 0);
        }
        h.r.begin_reattach(BTreeSet::from([awaited]));
        h.attach(1, handoff(HandoffRequest::Raise));
        if returned {
            h.attach(2, AttachTo::Workspace(awaited.into()));
            assert!(shown(&h.r, 1).is_some(), "the launch attached");
        } else {
            h.tick(RouterHarness::at(bound));
            let show = ServerMsg::OverviewRequest(OverviewRequest::Show);
            assert!(h.sent(1).contains(&show), "the launch shows the Overview");
        }
        focuses(&mut h, 1, bound);

        let (ws, t) = detached(&mut h);
        let tray = tray_reveals(&mut h, t);
        assert_eq!(opened(&tray), [], "returned: {returned}: {tray:?}");
        assert_eq!(shown(&h.r, 1), Some(ws), "returned: {returned}");
    }
}

/// A launch's window whose workspace ends before it said its mode shows the workspace detached last, as a window in
/// single window mode does, rather than close; a window that attached another way closes.
#[test]
fn a_launchs_window_whose_workspace_ends_at_once_shows_another() {
    for (attach, stays) in [(handoff(HandoffRequest::Raise), true), (NEW, false)] {
        let mut h = RouterHarness::new(config());
        h.attach(1, attach);
        let own = shown(&h.r, 1).expect("a workspace");
        let (other, _) = detached(&mut h);
        let end = ClientMsg::EndWorkspace {
            workspace: own.into(),
        };
        let now = h.r.now;
        h.from(1, end, now);
        assert!(h.r.model.workspace(own).is_none(), "it ended");
        assert_eq!(shown(&h.r, 1), stays.then_some(other));
        let closed = h.sent(1).contains(&ServerMsg::WindowClosed);
        assert_eq!(closed, !stays);
    }
}

#[test]
fn an_aborted_upgrade_keeps_the_tray_from_detaching_the_focused_workspace() {
    let (mut h, dest, t) = two_windows(WindowModeView::Window, WindowModeView::Single);
    let old = shown(&h.r, 2).unwrap();
    let _peer = h.handoff();
    h.fail_handoff();
    assert!(
        h.sent(2)
            .iter()
            .any(|m| matches!(m, ServerMsg::UpgradeAborted { .. }))
    );
    assert_eq!(opened(&tray_reveals(&mut h, t)), []);
    assert_eq!(shown(&h.r, 2), Some(old));
    assert_eq!(h.r.model.workspace(dest).unwrap().shown_in, None);
    let sent = h.sent(2);
    assert!(!raised(&sent));
    assert!(sent.iter().any(|m| matches!(m, ServerMsg::Notice { .. })));
    let here = h.r.connections.terms_of(1.into())[0];
    h.from(
        2,
        ClientMsg::Reveal {
            term: here.into(),
            activation_token: None,
        },
        h.r.now,
    );
    assert!(raised(&h.sent(1)), "a visible terminal is still reachable");
    assert_eq!(shown(&h.r, 2), Some(old));
}

#[test]
fn switches_cannot_strand_a_workspace_even_during_abort_replay() {
    let (mut h, dest, _) = two_windows(WindowModeView::Window, WindowModeView::Single);
    let old = shown(&h.r, 2);
    let switch = |to| ClientMsg::SwitchWorkspace { to, launch: None };
    let _peer = h.handoff();
    h.from(2, switch(AttachTo::Workspace(dest.into())), h.r.now);
    h.from(2, switch(NEW), h.r.now);
    h.fail_handoff();
    assert_eq!(shown(&h.r, 2), old);
    let sent = h.sent(2);
    assert!(
        sent.iter()
            .position(|m| matches!(m, ServerMsg::Notice { .. }))
            .unwrap()
            < sent
                .iter()
                .position(|m| matches!(m, ServerMsg::UpgradeAborted { .. }))
                .unwrap()
    );
    // A visible swap strands neither workspace.
    let other = shown(&h.r, 1).unwrap();
    h.from(2, switch(AttachTo::Workspace(other.into())), h.r.now);
    assert_eq!(shown(&h.r, 2), Some(other));
    assert_eq!(shown(&h.r, 1), old);
    // A window that attached later did not get UpgradeAborted.
    h.attach(3, NEW);
    h.from(3, switch(AttachTo::Workspace(dest.into())), h.r.now);
    assert_eq!(shown(&h.r, 3), Some(dest));
}

#[test]
fn an_upgrade_refused_before_pausing_also_protects_the_window() {
    let (mut h, dest, _) = two_windows(WindowModeView::Window, WindowModeView::Switcher);
    let old = shown(&h.r, 2);
    // Still in the restore queue at the start of this turn. The terminal
    // closed while waiting, so resuming the restore will skip it.
    h.r.starts
        .pending
        .push_back(witty_core::Effect::SpawnTerminal {
            id: TerminalId::from(999),
            cwd: None,
            launch: witty_core::Launch::default(),
        });
    let (ours, _peer) = witty_platform::seq_pair().unwrap();
    h.msg(
        crate::router::RouterMsg::Takeover(crate::router::takeover::TakeoverMsg::Requested {
            client: b"/opt/witty/witty".to_vec(),
            channel: ours.into(),
        }),
        h.r.now,
    );
    assert!(h.sent(2).iter().any(
        |m| matches!(m, ServerMsg::UpgradeAborted { text } if text.contains("still being restored"))
    ));
    h.from(
        2,
        ClientMsg::RaiseWorkspace {
            workspace: dest.into(),
            activation_token: None,
        },
        h.r.now,
    );
    assert_eq!(shown(&h.r, 2), old);
}

#[test]
fn a_delayed_reveal_of_a_detached_terminal_cannot_open_a_window_after_an_abort() {
    let (mut h, dest, t) = two_windows(WindowModeView::Window, WindowModeView::Window);
    let old = shown(&h.r, 1);
    let _peer = h.handoff();
    h.fail_handoff();
    h.sent(1);
    h.from(
        1,
        ClientMsg::Reveal {
            term: t.into(),
            activation_token: witty_protocol::WireToken::try_new("tok").ok(),
        },
        h.r.now,
    );
    let sent = h.sent(1);
    assert_eq!(opened(&sent), []);
    assert!(sent.iter().any(|m| matches!(m, ServerMsg::Notice { .. })));
    assert_eq!(shown(&h.r, 1), old);
    assert_eq!(h.r.model.workspace(dest).unwrap().shown_in, None);
}

#[test]
fn the_tray_can_still_show_a_terminal_in_an_empty_window_after_an_abort() {
    let (mut h, dest, t) = two_windows(WindowModeView::Window, WindowModeView::Single);
    h.attach(3, AttachTo::Overview);
    says(&mut h, 3, WindowModeView::Single);
    focuses(&mut h, 3, 1000);
    let _peer = h.handoff();
    h.fail_handoff();
    assert_eq!(opened(&tray_reveals(&mut h, t)), []);
    assert_eq!(shown(&h.r, 3), Some(dest));
    assert!(raised(&h.sent(3)));
}

#[test]
fn after_an_abort_a_new_workspace_launch_starts_its_command_in_its_own_window() {
    use witty_protocol::{LaunchSpec, WireText, WireVec};

    for waiting in [false, true] {
        let (mut h, _, _) = two_windows(WindowModeView::Window, WindowModeView::Single);
        let old = shown(&h.r, 2);
        let started = h.specs().len();
        let _peer = h.handoff();
        if !waiting {
            h.fail_handoff();
        }
        h.attach_launching(
            LAUNCH,
            handoff(HandoffRequest::NewWorkspace { cwd_from: None }),
            LaunchSpec {
                command: WireVec::cut(vec![WireText::cut("launched-program")]),
                ..LaunchSpec::default()
            },
        );
        if waiting {
            h.fail_handoff();
        }
        assert!(!h.sent(LAUNCH).contains(&ServerMsg::HandedOff));
        assert_eq!(shown(&h.r, 2), old);
        let workspace = shown(&h.r, LAUNCH).expect("the launch opened a workspace");
        assert_ne!(Some(workspace), old);
        let specs = h.specs();
        assert_eq!(specs.len(), started + 1);
        let (term, spec) = &specs[started];
        assert_eq!(h.r.model.workspace_of(*term), Some(workspace));
        assert!(spec.shell.iter().any(|s| s.contains("launched-program")));
    }
}

#[test]
fn after_an_abort_a_detached_workspace_opens_in_the_launching_window() {
    let (mut h, dest, _) = two_windows(WindowModeView::Window, WindowModeView::Single);
    let old = shown(&h.r, 2);
    let _peer = h.handoff();
    h.fail_handoff();
    let started = h.specs().len();
    h.attach(LAUNCH, handoff(HandoffRequest::Workspace(dest.into())));
    assert!(!h.sent(LAUNCH).contains(&ServerMsg::HandedOff));
    assert_eq!(shown(&h.r, LAUNCH), Some(dest));
    assert_eq!(shown(&h.r, 2), old);
    assert_eq!(h.specs().len(), started);
}

#[test]
fn after_an_abort_a_raise_or_visible_target_still_hands_off() {
    let (mut h, _, _) = two_windows(WindowModeView::Window, WindowModeView::Single);
    let old = [shown(&h.r, 1), shown(&h.r, 2)];
    let _peer = h.handoff();
    h.fail_handoff();
    let visible = old[0].unwrap();
    for (id, request, target) in [
        (LAUNCH, HandoffRequest::Raise, 2),
        (LAUNCH + 1, HandoffRequest::Workspace(visible.into()), 1),
    ] {
        h.attach(id, handoff(request));
        assert!(h.sent(id).contains(&ServerMsg::HandedOff));
        assert!(raised(&h.sent(target)));
        assert_eq!([shown(&h.r, 1), shown(&h.r, 2)], old);
        assert_eq!(shown(&h.r, id), None);
    }
}
