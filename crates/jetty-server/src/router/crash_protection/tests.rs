use jetty_core::{WindowId, WorkspaceId};
use jetty_protocol::CrashProtectionOffView::{self, KeeperLost, NoKeeper};
use jetty_protocol::{AttachTo, ClientMsg, ServerMsg, WireText};

use crate::router::RouterMsg;
use crate::router::test_support::{RouterHarness, config};

const TRAY: AttachTo = AttachTo::Tray { launch_token: None };
const NOBODY: [&str; 0] = [];

fn notice(why: CrashProtectionOffView) -> String {
    why.lines().join(" ")
}

/// The notices in `sent`, in order.
fn notices(sent: Vec<ServerMsg>) -> Vec<String> {
    let text = |m| match m {
        ServerMsg::Notice { text } => Some(text.to_string()),
        _ => None,
    };
    sent.into_iter().filter_map(text).collect()
}

/// What the newest Overview in `sent` says of crash protection.
fn in_overview(sent: &[ServerMsg]) -> Option<CrashProtectionOffView> {
    let view = sent.iter().rev().find_map(|m| match m {
        ServerMsg::Overview(v) => Some(v),
        _ => None,
    });
    view.expect("an Overview").crash_protection_off
}

fn lose_keeper(h: &mut RouterHarness) {
    let now = h.r.now;
    h.msg(RouterMsg::KeeperLost, now);
}

/// The name of the workspace window `w` shows, and the window gone, its workspace left detached.
fn detach(h: &mut RouterHarness, w: u64) -> String {
    let ws: WorkspaceId =
        h.r.connections
            .workspace_of(WindowId::from(w))
            .expect("a workspace");
    let name = h.r.model.workspace(ws).expect("the workspace").name.clone();
    let now = h.r.now;
    h.from(w, ClientMsg::Detach, now);
    name
}

#[test]
fn a_lost_keeper_tells_every_open_window_once() {
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Overview);
    h.attach(3, TRAY);
    for w in 1..=3 {
        let _ = h.sent(w);
    }

    lose_keeper(&mut h);
    lose_keeper(&mut h);

    assert_eq!(notices(h.sent(1)), [notice(KeeperLost)], "the window");
    let empty = h.sent(2);
    assert_eq!(in_overview(&empty), Some(KeeperLost));
    assert_eq!(notices(empty), [notice(KeeperLost)], "the empty window");
    assert_eq!(notices(h.sent(3)), NOBODY, "the tray");
}

/// With a workspace or empty; neither the tray before it nor the window after it is told.
#[test]
fn with_no_window_open_the_first_to_attach_is_told() {
    for first in [AttachTo::Default, AttachTo::Overview] {
        let mut h = RouterHarness::new(config());
        lose_keeper(&mut h);

        h.attach(3, TRAY);
        h.attach(1, first.clone());
        h.attach(2, AttachTo::Default);

        assert_eq!(notices(h.sent(3)), NOBODY, "the tray");
        assert_eq!(notices(h.sent(1)), [notice(KeeperLost)], "{first:?}");
        assert_eq!(notices(h.sent(2)), NOBODY, "a later window");
    }
}

/// A window that stopped reading is let go without the notice: with no other open, it waits for the next.
#[test]
fn a_window_that_refuses_the_notice_leaves_it_for_the_next() {
    let mut cfg = config();
    cfg.queue_budget.msgs = 32;
    let mut h = RouterHarness::new(cfg);
    h.attach(1, AttachTo::Default);
    let _ = h.sent(1);
    let open = |h: &RouterHarness| h.r.connections.get(WindowId::from(1)).is_some();
    while h
        .r
        .connections
        .get(WindowId::from(1))
        .is_some_and(|c| c.link.out.msg(ServerMsg::notice("filler")))
    {}
    assert!(open(&h), "the window is open before the keeper is lost");

    lose_keeper(&mut h);
    assert!(!open(&h), "the window took the notice");
    h.attach(2, AttachTo::Default);

    assert_eq!(notices(h.sent(2)), [notice(KeeperLost)]);
}

#[test]
fn a_server_configured_without_a_keeper_tells_its_first_window() {
    let mut cfg = config();
    cfg.crash_protection_off = Some(NoKeeper);
    let mut h = RouterHarness::new(cfg);

    h.attach(1, AttachTo::Overview);
    h.attach(2, AttachTo::Default);

    let first = h.sent(1);
    assert_eq!(in_overview(&first), Some(NoKeeper));
    assert_eq!(notices(first), [notice(NoKeeper)]);
    assert_eq!(notices(h.sent(2)), NOBODY, "a later window");
}

/// A window shows only its newest notice, so what it has to say on attach and what is held for it are lines of one.
#[test]
fn the_first_window_reads_its_own_notice_and_the_held_one() {
    let two_detached = || {
        let mut h = RouterHarness::new(config());
        h.attach(1, AttachTo::Default);
        h.attach(2, AttachTo::Default);
        detach(&mut h, 1);
        let newest = detach(&mut h, 2);
        (h, newest)
    };
    let expected = |newest: &str| {
        format!(
            "Reattached {newest} (1 more detached)\nNo tray here.\n{}",
            notice(KeeperLost)
        )
    };

    let (mut h, newest) = two_detached();
    h.r.desktop_services(false, true, Some(WireText::cut("No tray here.")));
    lose_keeper(&mut h);
    h.attach(3, AttachTo::Default);
    assert_eq!(notices(h.sent(3)), [expected(&newest)]);

    // An empty window that then shows a workspace. It is told at once what comes while it is open, so what is held
    // is put there directly.
    let (mut h, newest) = two_detached();
    h.attach(3, AttachTo::Overview);
    let _ = h.sent(3);
    h.r.connections.hold_hint("No tray here.".to_owned());
    h.r.connections.hold_crash_protection(notice(KeeperLost));
    h.r.attach_empty_window(WindowId::from(3), &AttachTo::Default, None);
    assert_eq!(notices(h.sent(3)), [expected(&newest)]);
}
