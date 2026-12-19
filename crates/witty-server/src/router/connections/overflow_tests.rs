//! A window whose queue refuses a message is skipped at once and let go at
//! the turn's one detach point, before any later message is handled.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_core::TabId;
use witty_protocol::{AttachTo, ClientMsg, ServerMsg, WireToken};

use super::Connections;
use super::tests::{connected, ms, w, workspace_of};
use crate::router::test_support::{self, LIVENESS, RouterHarness, memory_link};
use crate::router::{RouterMsg, Wake};
use crate::{HelperEnd, HelperExit, HelperLauncher, QueueBudget, ServerConfig};

/// A tray helper launcher that hands each launch's exit reporter and token to the test.
struct Launcher(Sender<(HelperExit, WireToken)>);

impl Launcher {
    fn new() -> (Arc<Self>, Receiver<(HelperExit, WireToken)>) {
        let (tx, rx) = unbounded();
        (Arc::new(Self(tx)), rx)
    }
}

impl HelperLauncher for Launcher {
    fn launch(
        &self,
        exit: HelperExit,
        _session_bus: Option<&str>,
        token: &WireToken,
    ) -> std::io::Result<()> {
        let _ = self.0.send((exit, token.clone()));
        Ok(())
    }
}

#[test]
fn the_overflow_fake_meets_the_launcher_contract_without_a_session_bus() {
    // This fixture records only the token and exit reporter.
    let (launcher, recorded) = Launcher::new();
    crate::testing::helper::launched(&*launcher, None, &HelperEnd::Exited, |token| {
        let (exit, observed) = recorded.try_recv().expect("launch");
        assert_eq!(&observed, token);
        exit.ended(HelperEnd::Exited);
    });
}

/// Window 1 (focused last, the source of a pending tab drop)
/// and the tray overflow in the middle of a turn. Every later lookup in that
/// turn skips them at once; the model still shows window 1's workspace until
/// the turn's one detach point, which comes after the message and before the
/// timers: the drop is cancelled there, before its deadline would move the tab
/// out to a window that is gone. Each connection is cut once, and window 1's
/// workspace survives, detached, with both its tabs; the tray's drop is
/// reported to the helper's launcher, which starts it again when it exits.
#[test]
fn an_overflow_mid_turn_hides_the_window_at_once_and_detaches_it_once() {
    let (launcher, exits) = Launcher::new();
    let mut cfg = ServerConfig::for_tests();
    cfg.queue_budget.msgs = 32;
    cfg.helper = Some(launcher);
    let claim = ms(cfg.intervals.drop_claim);
    let mut h = RouterHarness::new(cfg);
    h.attach(1, AttachTo::Default);
    let (first, token) = exits.try_recv().expect("window 1 launches the helper");
    h.attach(2, AttachTo::Default);
    // The helper's own connection: it sends its launch's token.
    let launch_token = Some(token);
    h.attach(3, AttachTo::Tray { launch_token });
    let ws1 = workspace_of(&h, 1);
    h.from(
        1,
        ClientMsg::NewTab { cwd_from: None },
        RouterHarness::at(0),
    );
    let tab: TabId = h.r.model.workspace(ws1).expect("workspace 1").tabs[1].id;
    h.from(
        2,
        ClientMsg::WindowFocused { focused: true },
        RouterHarness::at(0),
    );
    // Later than window 2: focus is stamped with the turn's `now`.
    h.from(
        1,
        ClientMsg::WindowFocused { focused: true },
        RouterHarness::at(1),
    );
    h.from(
        1,
        ClientMsg::DropTabOutside { tab: tab.into() },
        RouterHarness::at(1),
    );
    assert_eq!(
        h.r.connections.last_focused_window(),
        Some(w(1)),
        "window 1 focused last"
    );
    for n in 1..=3 {
        let _ = h.sent(n);
    }

    // In the middle of a turn: twice the budget, to window 1 and the tray (a
    // queue refuses once it is over its budget).
    for _ in 0..64 {
        h.r.connections.send(w(1), ServerMsg::notice("filler"));
        h.r.connections.send(w(3), ServerMsg::notice("filler"));
    }

    assert_eq!(
        h.r.connections.last_focused_window(),
        Some(w(2)),
        "window 1 still focused last"
    );
    assert!(!h.r.connections.is_tray(w(3)), "the tray is still the tray");
    assert_eq!(
        h.r.connections.delivery_mode(w(1)),
        None,
        "window 1 still takes deliveries"
    );
    assert_eq!(
        h.r.connections.delivery_mode(w(3)),
        None,
        "the tray still takes deliveries"
    );
    assert!(
        h.r.tab_drop.deadline().is_some(),
        "the drop is still pending before the turn's detach point"
    );
    assert_eq!(
        h.r.model.workspace(ws1).and_then(|wk| wk.shown_in),
        Some(w(1)),
        "the model still shows window 1's workspace before the turn's detach point"
    );
    assert_eq!(
        (h.cuts(1), h.cuts(3)),
        (0, 0),
        "cut before the detach point"
    );

    // The turn's detach point, in a turn at the drop's deadline.
    h.tick(RouterHarness::at(1 + claim));

    assert!(!connected(&h, 1), "window 1 is still connected");
    assert!(!connected(&h, 3), "the tray is still connected");
    let wk =
        h.r.model
            .workspace(ws1)
            .expect("window 1's workspace survives");
    assert_eq!(wk.shown_in, None, "window 1's workspace is still shown");
    assert_eq!(wk.tabs.len(), 2, "both tabs stay in the workspace");
    assert_eq!(h.r.tab_drop.deadline(), None, "the drop is still pending");
    assert_eq!(h.r.connections.last_focused_window(), Some(w(2)));

    // The tray helper's process notices its dropped connection and exits:
    // the drop asked for it to be started again.
    first.ended(HelperEnd::Exited);
    h.tick(RouterHarness::at(1 + claim * 2));
    assert!(
        exits.try_recv().is_ok(),
        "the helper was not started again: the tray's drop was not reported"
    );
    assert_eq!(
        (h.cuts(1), h.cuts(2), h.cuts(3)),
        (1, 0, 1),
        "cuts of windows 1, 2 and the tray"
    );
}

/// A window marked after the turn's detach point (here by the Overview the
/// turn publishes last) is let go before the next message is handled, though
/// that message already waits: an attach to its workspace then succeeds. The
/// router's wait takes the message or the timer at random when both are ready,
/// so the scenario runs 16 times.
#[test]
fn a_window_marked_after_the_point_is_let_go_before_the_next_message() {
    for round in 0..16 {
        let (mut r, inbox) = test_support::router_and_inbox(test_support::config());
        let now = r.now;
        let mut poll = now.at + LIVENESS;
        let cuts = Arc::new(AtomicUsize::new(0));
        let budget = QueueBudget::default();
        let (link, session) = memory_link(w(1), AttachTo::Default, budget, Arc::clone(&cuts));
        r.turn(
            Wake::Msg(RouterMsg::Attach(link)),
            now,
            &mut None,
            &mut poll,
        );
        let subscribe = RouterMsg::FromClient(w(1), ClientMsg::SubscribeOverview { on: true });
        r.turn(Wake::Msg(subscribe), now, &mut None, &mut poll);
        let ws1 = r
            .connections
            .workspace_of(w(1))
            .expect("window 1's workspace");
        // Its session takes what waits, then ends: its queue refuses
        // everything from now on, the coalesced Overview too.
        session.latest.take_into(&mut Vec::new());
        drop(session);

        // A turn with no message: only the Overview published after the
        // point is sent to window 1.
        r.want_fresh_overview(w(1));
        r.turn(Wake::Timeout, now, &mut None, &mut poll);
        assert!(r.connections.has_overflowed(), "window 1 was not marked");
        assert_eq!(
            r.model.workspace(ws1).and_then(|wk| wk.shown_in),
            Some(w(1))
        );

        let (link, _session) = memory_link(
            w(2),
            AttachTo::Workspace(ws1.into()),
            budget,
            Arc::default(),
        );
        inbox
            .send(RouterMsg::Attach(link))
            .expect("the inbox is open");
        // As `Router::run` turns, until nothing waits.
        while r.connections.has_overflowed() || !r.rx.is_empty() {
            let wake = r.next(poll);
            r.turn(wake, now, &mut None, &mut poll);
        }

        assert_eq!(
            r.model.workspace(ws1).and_then(|wk| wk.shown_in),
            Some(w(2)),
            "round {round}: the attach was handled before window 1 was let go"
        );
        assert_eq!(
            cuts.load(Ordering::SeqCst),
            1,
            "round {round}: cuts of window 1"
        );
    }
}

/// Holds a text for the next window that attaches, or for window 1 as it attaches.
type Hold = fn(&mut Connections, String);

/// Everything held for the next window that attaches.
const HELD: [(&str, Hold); 5] = [
    ("a fallback shell", |c, text| {
        c.begin_attach(w(1));
        c.tell_of_fallback_shell(text);
    }),
    ("a failed start", |c, text| {
        c.begin_attach(w(1));
        c.tell_of_failed_start(text);
    }),
    ("those not started", Connections::hold_unstarted),
    ("the desktop hint", Connections::hold_hint),
    ("crash protection", Connections::hold_crash_protection),
];

/// Window 1, open on a router with a small queue budget.
fn one_window() -> RouterHarness {
    let mut cfg = ServerConfig::for_tests();
    cfg.queue_budget.msgs = 32;
    let mut h = RouterHarness::new(cfg);
    h.attach(1, AttachTo::Default);
    let _ = h.sent(1);
    h
}

/// The notices the next window is sent as it attaches. It is an empty one: a terminal that starts makes a failed start
/// no news.
fn next_window_reads(h: &mut RouterHarness) -> Vec<String> {
    h.attach(2, AttachTo::Overview);
    let text = |m| match m {
        ServerMsg::Notice { text } => Some(text.to_string()),
        _ => None,
    };
    h.sent(2).into_iter().filter_map(text).collect()
}

#[test]
fn a_window_that_overflowed_as_it_attached_leaves_what_is_held_for_the_next() {
    for (what, hold) in HELD {
        let mut h = one_window();
        hold(&mut h.r.connections, "held".to_owned());
        h.r.connections.mark_overflowed(w(1));

        h.r.connections
            .give_attach_notice(w(1), Some("its own".to_owned()));

        assert_eq!(next_window_reads(&mut h), ["held"], "{what}");
    }
}

/// Its queue refuses the attach notice itself. Only what is held goes to the next window, not what the attach said.
#[test]
fn a_window_that_refuses_its_attach_notice_leaves_what_is_held_for_the_next() {
    for (what, hold) in HELD {
        let mut h = one_window();
        hold(&mut h.r.connections, "held".to_owned());
        let full = |h: &RouterHarness| {
            let c = h.r.connections.get(w(1)).expect("window 1 is open");
            !c.link.out.msg(ServerMsg::notice("filler"))
        };
        while !full(&h) {}

        h.r.connections
            .give_attach_notice(w(1), Some("its own".to_owned()));

        assert!(h.r.connections.get(w(1)).is_none(), "{what}: not refused");
        assert_eq!(next_window_reads(&mut h), ["held"], "{what}");
    }
}
