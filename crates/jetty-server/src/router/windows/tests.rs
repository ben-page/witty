//! A dropped tab's claim window at a fake `now`: what a claim, a second
//! claim, the source leaving, or the window ending unclaimed leaves behind
//! once the deadline has passed. Moved from `tests/windows.rs`, where each
//! waited out the real window.

use std::time::Duration;

use jetty_core::{TabId, WindowId, WorkspaceId};
use jetty_protocol::{AttachTo, ClientMsg, ServerMsg};

use crate::router::Moment;
use crate::router::test_support::{RouterHarness, config};

fn w(n: u64) -> WindowId {
    WindowId::from(n)
}

/// `d` as the milliseconds [`RouterHarness::at`] takes.
fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("an interval in range")
}

/// Windows 1 to `windows`, each on a workspace of its own; window 1 with
/// two tabs. What they were sent so far is taken.
fn harness(windows: u64) -> RouterHarness {
    let mut h = RouterHarness::new(config());
    // The status and busy polls stay out of these turns.
    h.next_poll = RouterHarness::at(3_600_000).at;
    for n in 1..=windows {
        h.attach(n, AttachTo::Default);
    }
    h.from(
        1,
        ClientMsg::NewTab { cwd_from: None },
        RouterHarness::at(0),
    );
    for n in 1..=windows {
        let _ = h.sent(n);
    }
    h
}

/// The tabs of the workspace window `n` shows, in order.
fn tabs(h: &RouterHarness, n: u64) -> Vec<TabId> {
    tabs_of(h, h.r.connections.workspace_of(w(n)).expect("a window"))
}

/// The tabs of workspace `ws`, in order.
fn tabs_of(h: &RouterHarness, ws: WorkspaceId) -> Vec<TabId> {
    h.r.model
        .workspace(ws)
        .map_or_default(|wk| wk.tabs.iter().map(|t| t.id).collect())
}

/// The `Moment` at which a drop made at `at(0)` can no longer be claimed.
fn deadline(h: &RouterHarness) -> u64 {
    ms(h.r.intervals.drop_claim)
}

/// Window `from` drops `tab` outside itself at `at(0)`.
fn drop_tab(h: &mut RouterHarness, from: u64, tab: TabId) {
    h.from(
        from,
        ClientMsg::DropTabOutside { tab: tab.into() },
        RouterHarness::at(0),
    );
}

/// Window `by` claims `tab` at `now`.
fn claim(h: &mut RouterHarness, by: u64, tab: TabId, index: Option<u32>, now: Moment) {
    h.from(
        by,
        ClientMsg::ClaimDroppedTab {
            tab: tab.into(),
            index,
        },
        now,
    );
}

/// Whether `sent` holds an `OpenWindow` or a `TabDropOffered`.
fn opens_or_offers(sent: &[ServerMsg]) -> bool {
    sent.iter().any(|m| {
        matches!(
            m,
            ServerMsg::OpenWindow { .. } | ServerMsg::TabDropOffered { .. }
        )
    })
}

/// Turns at the claim window's end and well past it.
fn past_the_window(h: &mut RouterHarness) {
    let end = deadline(h);
    h.tick(RouterHarness::at(end));
    h.tick(RouterHarness::at(10 * end));
}

#[test]
fn claimed_drop_moves_the_tab_to_the_claiming_window() {
    let mut h = harness(2);
    let kept = tabs(&h, 1)[0];
    let tab = tabs(&h, 1)[1];
    let b_tab = tabs(&h, 2)[0];

    drop_tab(&mut h, 1, tab);
    assert!(
        h.sent(2)
            .contains(&ServerMsg::TabDropOffered { tab: tab.into() }),
        "window 2 was not offered the tab"
    );
    let to_source = h.sent(1);
    assert!(
        !to_source
            .iter()
            .any(|m| matches!(m, ServerMsg::TabDropOffered { .. })),
        "the source is offered its own tab: {to_source:?}"
    );
    let last_chance = RouterHarness::at(deadline(&h) - 1);
    claim(&mut h, 2, tab, Some(0), last_chance);
    assert_eq!(tabs(&h, 2), vec![tab, b_tab], "first");
    let ws = h.r.connections.workspace_of(w(2)).expect("a window");
    assert_eq!(
        h.r.model.workspace(ws).map(|wk| wk.active_tab),
        Some(0),
        "and active"
    );
    assert_eq!(tabs(&h, 1), vec![kept]);
    let term = h.r.connections.terms_of(w(2))[0];
    h.from(
        2,
        ClientMsg::Text {
            term: term.get().into(),
            text: jetty_protocol::WireText::cut("claimed"),
        },
        last_chance,
    );
    assert_eq!(h.terminal(term).take_written(), b"claimed");

    let _ = h.sent(1);
    past_the_window(&mut h);
    let sent = h.sent(1);
    assert!(
        !opens_or_offers(&sent),
        "the claimed drop still resolved: {sent:?}"
    );
    assert_eq!(tabs(&h, 2), vec![tab, b_tab]);
}

#[test]
fn unclaimed_drop_of_the_only_tab_does_nothing() {
    let mut h = harness(2);
    h.from(
        1,
        ClientMsg::CloseTab {
            tab: tabs(&h, 1)[1].into(),
        },
        RouterHarness::at(0),
    );
    let tab = tabs(&h, 1)[0];
    let workspaces = h.r.model.workspaces().count();
    let _ = h.sent(1);

    drop_tab(&mut h, 1, tab);
    assert!(
        h.sent(2)
            .contains(&ServerMsg::TabDropOffered { tab: tab.into() }),
        "window 2 was not offered the tab"
    );
    let last_chance = RouterHarness::at(deadline(&h) - 1);
    h.tick(last_chance);
    assert!(h.r.tab_drop.deadline().is_some(), "the drop ended early");

    past_the_window(&mut h);
    assert!(
        h.r.tab_drop.deadline().is_none(),
        "the drop is still pending"
    );
    let sent = h.sent(1);
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ServerMsg::OpenWindow { .. } | ServerMsg::WindowClosed)),
        "{sent:?}"
    );
    assert!(h.r.connections.shows(w(1)).is_some(), "the window closed");
    assert_eq!(tabs(&h, 1), vec![tab], "still has its tab");
    assert_eq!(h.r.model.workspaces().count(), workspaces);
}

#[test]
fn second_claim_is_ignored() {
    let mut h = harness(3);
    let tab = tabs(&h, 1)[1];
    drop_tab(&mut h, 1, tab);
    for n in [2, 3] {
        assert!(
            h.sent(n)
                .contains(&ServerMsg::TabDropOffered { tab: tab.into() }),
            "window {n} was not offered the tab"
        );
    }

    claim(&mut h, 2, tab, None, RouterHarness::at(1));
    claim(&mut h, 3, tab, None, RouterHarness::at(2));
    past_the_window(&mut h);

    assert_eq!(tabs(&h, 1).len(), 1);
    assert_eq!(tabs(&h, 2).len(), 2, "the first claimer has the tab");
    assert!(tabs(&h, 2).contains(&tab));
    assert_eq!(tabs(&h, 3).len(), 1, "the other's tab count is unchanged");
    let sent = h.sent(1);
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ServerMsg::OpenWindow { .. })),
        "{sent:?}"
    );
}

#[test]
fn source_leaving_cancels_the_drop() {
    let mut h = harness(2);
    let ws = h.r.connections.workspace_of(w(1)).expect("a window");
    let before = tabs(&h, 1);
    let tab = before[1];
    drop_tab(&mut h, 1, tab);
    assert!(
        h.sent(2)
            .contains(&ServerMsg::TabDropOffered { tab: tab.into() }),
        "window 2 was not offered the tab"
    );

    h.from(1, ClientMsg::Detach, RouterHarness::at(1));
    assert!(
        h.r.connections.shows(w(1)).is_none(),
        "window 1 did not leave"
    );
    claim(&mut h, 2, tab, None, RouterHarness::at(2));
    past_the_window(&mut h);

    assert_eq!(tabs(&h, 2).len(), 1, "the claim took the tab");
    let sent = h.sent(2);
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ServerMsg::OpenWindow { .. })),
        "{sent:?}"
    );
    assert_eq!(tabs_of(&h, ws), before, "the tab left its workspace");
}
