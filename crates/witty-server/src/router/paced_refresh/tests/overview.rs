//! The Overview caused by terminal output, at a fake `now`: a burst costs one Overview now and one at the interval's
//! end; a client's change, a `Sync` or an exit in between publishes at once and leaves nothing behind, and the
//! needs-you count is never held.

use witty_core::{TerminalId, WindowId};
use witty_protocol::{AttachTo, AttentionView, ClientMsg, OverviewView, ServerMsg};

use super::{PACE, W, at, retitle, two_tabs};
use crate::ServerConfig;
use crate::router::test_support::RouterHarness;

/// The tray helper's connection, in the tests that have one.
const TRAY: u64 = 2;

/// Terminal `t` in the Overview `v`.
fn overview_title(v: &OverviewView, t: TerminalId) -> Option<String> {
    let t = witty_protocol::TerminalId::from(t.get());
    v.workspaces
        .iter()
        .flat_map(|w| w.tabs.iter().flat_map(|tab| tab.terminals.iter()))
        .find(|o| o.view.id == t)
        .map(|o| o.view.title.as_str().to_owned())
}

/// For each Overview among `sent`, in order, terminal `t`'s title in it (`None` once `t` is gone).
fn overview_titles(sent: &[ServerMsg], t: TerminalId) -> Vec<Option<String>> {
    sent.iter()
        .filter_map(|m| match m {
            ServerMsg::Overview(v) => Some(overview_title(v, t)),
            _ => None,
        })
        .collect()
}

/// How many Overviews are among `sent`.
fn overview_count(sent: &[ServerMsg]) -> usize {
    sent.iter()
        .filter(|m| matches!(m, ServerMsg::Overview(_)))
        .count()
}

/// [`two_tabs`]'s window, subscribed to the Overview at `at(0)`; what it was sent so far is taken.
fn subscribed() -> (RouterHarness, TerminalId, TerminalId) {
    let (mut h, t, first) = two_tabs();
    h.from(W, ClientMsg::SubscribeOverview { on: true }, at(0));
    assert_eq!(overview_count(&h.sent(W)), 1, "the subscription's Overview");
    (h, t, first)
}

/// Titles `a`, `b`, `c` in three turns: `a`'s Overview goes at once, `b` and `c` wait, and only `c`'s goes at the
/// interval's end, which the router wakes for with no further event.
#[test]
fn a_title_burst_publishes_one_overview_now_and_the_last_at_the_interval_end() {
    let (mut h, t, _) = subscribed();

    retitle(&mut h, t, "a", 1);
    assert_eq!(
        overview_titles(&h.sent(W), t),
        [Some("a".to_owned())],
        "the first title"
    );

    retitle(&mut h, t, "b", 2);
    retitle(&mut h, t, "c", 3);
    assert_eq!(
        overview_count(&h.sent(W)),
        0,
        "Overviews inside the interval"
    );
    assert_eq!(
        h.r.next_wake(h.next_poll),
        at(1 + PACE).at,
        "the router does not wake for the last title"
    );

    h.tick(at(1 + PACE - 1));
    assert_eq!(
        overview_count(&h.sent(W)),
        0,
        "an Overview before the interval ended"
    );

    h.tick(at(1 + PACE));
    assert_eq!(
        overview_titles(&h.sent(W), t),
        [Some("c".to_owned())],
        "the interval's end"
    );
    h.tick(at(1 + 2 * PACE));
    assert_eq!(overview_count(&h.sent(W)), 0, "a duplicate after the flush");
}

/// An attention change while an Overview waits publishes one at once, with the latest title; nothing is left for the
/// interval's end.
#[test]
fn a_client_change_publishes_the_overview_at_once() {
    let (mut h, t, _) = subscribed();
    retitle(&mut h, t, "a", 1);
    let _ = h.sent(W);
    retitle(&mut h, t, "b", 2);
    assert_eq!(overview_count(&h.sent(W)), 0, "the second title waits");

    h.from(
        W,
        ClientMsg::SetAttention {
            term: witty_protocol::TerminalId::from(t.get()),
            attention: AttentionView::Watched,
        },
        at(5),
    );
    assert_eq!(
        overview_titles(&h.sent(W), t),
        [Some("b".to_owned())],
        "the attention change's Overview"
    );

    h.tick(at(1 + PACE));
    assert_eq!(
        overview_count(&h.sent(W)),
        0,
        "a stale Overview at the interval's end"
    );
}

/// A program reports Blocked while the Overview waits: the needs-you count goes in the same turn; the Overview waits
/// for the interval's end.
#[test]
fn the_needs_you_count_is_not_paced() {
    let (mut h, t, _) = subscribed();
    let program = h.terminal(t);
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    program.set_foreground(Some(shell + 1));
    retitle(&mut h, t, "a", 1);
    let _ = h.sent(W);
    assert_eq!(h.r.needs_you_count(), 0);

    program.output(b"\x1b]7501;state=blocked\x1b\\");
    h.tick(at(2));
    let sent = h.sent(W);
    assert!(
        sent.iter()
            .any(|m| matches!(m, ServerMsg::NeedsYou { count: 1 })),
        "the count in the report's turn: {sent:?}"
    );
    assert_eq!(overview_count(&sent), 0, "the Overview waits");

    h.tick(at(1 + PACE));
    assert_eq!(overview_count(&h.sent(W)), 1, "the interval's end");
}

/// The tray follows a detached workspace's terminal; its second title waits when the terminal exits. The exit
/// publishes an Overview without it at once, and nothing is left waiting, so the router has nothing to wake for.
#[test]
fn the_last_terminal_exiting_publishes_the_overview_at_once() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(W, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(W))[0];
    h.attach(TRAY, AttachTo::Tray { launch_token: None });
    h.from(W, ClientMsg::Detach, at(0));
    let _ = h.sent(TRAY);

    retitle(&mut h, t, "a", 1);
    assert_eq!(
        overview_titles(&h.sent(TRAY), t),
        [Some("a".to_owned())],
        "the first title"
    );
    retitle(&mut h, t, "b", 2);
    assert_eq!(overview_count(&h.sent(TRAY)), 0, "the second title waits");
    assert_eq!(
        h.r.next_wake(h.next_poll),
        at(1 + PACE).at,
        "the router does not wake for the waiting Overview"
    );

    h.terminal(t).exit(Some(0));
    h.tick(at(5));
    assert!(h.r.terminals.is_empty(), "the last terminal is still alive");
    assert_eq!(
        overview_titles(&h.sent(TRAY), t),
        [None],
        "the exit's Overview"
    );
    assert_eq!(
        h.r.overview.deadline(),
        None,
        "an Overview still waits after the exit"
    );
    h.tick(at(1 + PACE));
    assert_eq!(
        overview_count(&h.sent(TRAY)),
        0,
        "a stale Overview at the interval's end"
    );
}

/// With no window, no terminal and nothing else to wake for, a waiting Overview still keeps the router from its idle
/// wait, and is its next wake.
#[test]
fn a_pending_overview_keeps_the_router_from_idling() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    assert!(h.r.idle(), "a fresh router with nothing in it");

    h.r.overview.mark_stale_from_output();
    h.tick(at(1));
    h.r.overview.mark_stale_from_output();
    h.tick(at(2));
    assert!(!h.r.idle(), "idle while an Overview waits");
    assert_eq!(h.r.next_wake(h.next_poll), at(1 + PACE).at);

    h.tick(at(1 + PACE));
    assert!(h.r.idle(), "the flush left something waiting");
}

/// A `Sync` while an Overview waits: the Overview with the latest title is queued before `Synced`, and none follows
/// at the interval's end.
#[test]
fn sync_flushes_a_pending_overview_before_its_answer() {
    let (mut h, t, _) = subscribed();
    retitle(&mut h, t, "a", 1);
    retitle(&mut h, t, "b", 2);
    let _ = h.sent(W);

    h.from(W, ClientMsg::Sync { id: 7 }, at(5));
    let sent = h.sent(W);
    let overview = sent
        .iter()
        .position(|m| matches!(m, ServerMsg::Overview(_)))
        .expect("the waiting Overview was not flushed");
    let synced = sent
        .iter()
        .position(|m| matches!(m, ServerMsg::Synced { id: 7 }))
        .expect("no Synced");
    assert!(overview < synced, "Synced before the Overview: {sent:?}");
    assert_eq!(
        overview_titles(&sent, t),
        [Some("b".to_owned())],
        "the flushed title"
    );

    h.tick(at(1 + PACE));
    assert_eq!(
        overview_count(&h.sent(W)),
        0,
        "a stale Overview at the interval's end"
    );
}
