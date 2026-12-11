//! Review focus 1 to 3 of the `Connections` cut: an overflow in the middle of
//! a turn, an empty window that takes a workspace, and the derived sets.

use jetty_core::{TabId, TerminalId, WindowId, WorkspaceId};
use jetty_protocol::{AttachTo, ClientMsg, ClientPrefs, ServerMsg, WindowModeView};

use super::connection::{shown_set, streamed_set};
use crate::ServerConfig;
use crate::router::test_support::RouterHarness;

/// What a window streams, counts as shown, and streams as preview only.
type Sets = (Vec<TerminalId>, Vec<TerminalId>, Option<TerminalId>);

/// What a window shows, its preview, and whether its Overview is open.
type Inputs = (Vec<TerminalId>, Option<TerminalId>, bool);

fn w(n: u64) -> WindowId {
    WindowId::from(n)
}

fn ms(d: std::time::Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("an interval in range")
}

/// Whether the router has a connection `n`, of any kind, marked overflowed
/// or not.
fn connected(h: &RouterHarness, n: u64) -> bool {
    h.r.connections.any(w(n)).is_some()
}

/// The workspace window `n` shows.
fn workspace_of(h: &RouterHarness, n: u64) -> WorkspaceId {
    h.r.connections.workspace_of(w(n)).expect("a window")
}

/// The terminals of window `n`'s workspace.
fn terms_of(h: &RouterHarness, n: u64) -> Vec<TerminalId> {
    h.r.connections.terms_of(w(n))
}

/// Window `n`'s derived sets: what it streams, what counts as shown, and the
/// preview it does not also show.
fn sets(h: &RouterHarness, n: u64) -> Sets {
    let c = h.r.connections.get(w(n)).expect("a connection");
    (c.streamed().to_vec(), c.shown().to_vec(), c.preview_only())
}

/// Window `n`'s inputs to its derived sets: what it shows, its preview, and
/// whether its Overview is open.
fn inputs(h: &RouterHarness, n: u64) -> Inputs {
    let c = h.r.connections.get(w(n)).expect("a connection");
    let s = c.shows().expect("a window");
    (s.visible().to_vec(), c.preview(), s.subscribed())
}

/// Window `n`'s prefs, preview, focus and when it gained it, and whether it
/// receives the Overview, as an empty window or as a window.
fn kept(
    h: &RouterHarness,
    n: u64,
) -> (
    ClientPrefs,
    Option<TerminalId>,
    bool,
    Option<std::time::Instant>,
    bool,
) {
    let c = h.r.connections.get(w(n)).expect("a connection");
    (
        c.prefs.clone(),
        c.preview(),
        c.focus.focused,
        c.focus.at,
        c.subscribed(),
    )
}

/// Review focus 1. Window 1 (focused last, the source of a pending tab drop)
/// and the tray overflow in the middle of a turn. Every later lookup in that
/// turn skips them at once; the model still shows window 1's workspace until
/// the turn's one detach point, which comes after the message and before the
/// timers: the drop is cancelled there, before its deadline would move the tab
/// out to a window that is gone. Each connection is cut once, and window 1's
/// workspace survives, detached, with both its tabs.
#[test]
fn an_overflow_mid_turn_hides_the_window_at_once_and_detaches_it_once() {
    let mut cfg = ServerConfig::for_tests();
    cfg.queue_budget.msgs = 32;
    let claim = ms(cfg.intervals.drop_claim);
    let mut h = RouterHarness::new(cfg);
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Default);
    h.attach(3, AttachTo::Tray);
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
    h.from(
        1,
        ClientMsg::WindowFocused { focused: true },
        RouterHarness::at(0),
    );
    h.from(
        1,
        ClientMsg::DropTabOutside { tab: tab.into() },
        RouterHarness::at(0),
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
    h.r.claim_dropped_tab(w(2), tab, None);
    assert_eq!(
        h.r.model.workspace_of_tab(tab),
        Some(ws1),
        "the tab was claimed"
    );
    assert_eq!(
        h.r.model.workspace(ws1).and_then(|wk| wk.shown_in),
        Some(w(1)),
        "the model's detach ran before the turn's detach point"
    );
    assert_eq!(
        (h.cuts(1), h.cuts(3)),
        (0, 0),
        "cut before the detach point"
    );

    // The turn's detach point, in a turn at the drop's deadline.
    h.tick(RouterHarness::at(claim));

    assert!(!connected(&h, 1), "window 1 is still connected");
    assert!(!connected(&h, 3), "the tray is still connected");
    let wk =
        h.r.model
            .workspace(ws1)
            .expect("window 1's workspace survives");
    assert_eq!(wk.shown_in, None, "window 1's workspace is still shown");
    assert_eq!(wk.tabs.len(), 2, "the dropped tab left its workspace");
    assert!(h.r.pending_drop.is_none(), "the drop is still pending");
    assert_eq!(h.r.connections.last_focused_window(), Some(w(2)));

    h.tick(RouterHarness::at(claim * 2));
    assert_eq!(
        (h.cuts(1), h.cuts(2), h.cuts(3)),
        (1, 0, 1),
        "cuts of windows 1, 2 and the tray"
    );
}

/// Review focus 2. An empty window that chooses a workspace keeps its prefs,
/// its Overview subscription, its preview (still streamed, and alone counted
/// as shown while its Overview is open) and its focus.
#[test]
fn an_empty_window_keeps_its_state_when_it_takes_a_workspace() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(1, AttachTo::Default);
    let t = terms_of(&h, 1)[0];
    h.attach(2, AttachTo::Overview);
    let prefs = ClientPrefs {
        window_mode: WindowModeView::Single,
        auto_workspace_per_repo: true,
    };
    h.from(2, ClientMsg::SetPrefs(prefs.clone()), RouterHarness::at(0));
    h.from(
        2,
        ClientMsg::WindowFocused { focused: true },
        RouterHarness::at(0),
    );
    h.from(
        2,
        ClientMsg::Preview {
            term: Some(t.into()),
        },
        RouterHarness::at(0),
    );
    let before = kept(&h, 2);
    assert_eq!(
        (before.0.clone(), before.1, before.2, before.4),
        (prefs, Some(t), true, true),
        "the empty window's state"
    );
    assert!(before.3.is_some(), "the empty window never gained focus");

    h.from(
        2,
        ClientMsg::SwitchWorkspace {
            to: AttachTo::NewWorkspace {
                cwd_from: None,
                name: None,
            },
            launch: None,
        },
        RouterHarness::at(1),
    );

    assert!(
        h.r.connections.shows(w(2)).is_some(),
        "window 2 shows no workspace"
    );
    assert_eq!(kept(&h, 2), before, "window 2 lost its state");
    let (visible, _, _) = inputs(&h, 2);
    assert!(!visible.is_empty() && !visible.contains(&t));
    let mut streamed = visible;
    streamed.push(t);
    assert_eq!(
        sets(&h, 2),
        (streamed, vec![t], Some(t)),
        "window 2's preview is not streamed and shown as before"
    );
}

/// The derived sets that window 1 is given for `show` (its active tab holds
/// terminal `t`), `preview` (it asks to preview `t`) and `open` (its Overview
/// is open), and the inputs they come from. A window previews only while its
/// Overview is open.
fn derived(show: bool, preview: bool, open: bool) -> (TerminalId, Inputs, Sets) {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(1, AttachTo::Default);
    let t = terms_of(&h, 1)[0];
    h.from(
        1,
        ClientMsg::NewTab { cwd_from: None },
        RouterHarness::at(0),
    );
    if show {
        let ws = workspace_of(&h, 1);
        let first = h.r.model.workspace(ws).expect("workspace").tabs[0].id;
        h.from(
            1,
            ClientMsg::SelectTab { tab: first.into() },
            RouterHarness::at(0),
        );
    }
    if open {
        h.from(
            1,
            ClientMsg::SubscribeOverview { on: true },
            RouterHarness::at(0),
        );
    }
    if preview {
        h.from(
            1,
            ClientMsg::Preview {
                term: Some(t.into()),
            },
            RouterHarness::at(0),
        );
    }
    (t, inputs(&h, 1), sets(&h, 1))
}

/// Review focus 3. For every combination of (shows `t`, previews `t`,
/// Overview open), what window 1 streams, counts as shown and streams as
/// preview only equal `streamed_set` and `shown_set` of its inputs, and the
/// table below.
#[test]
fn the_visibility_sets_match_streamed_set_and_shown_set_for_every_combination() {
    for show in [false, true] {
        for preview in [false, true] {
            for open in [false, true] {
                let (t, (visible, p, subscribed), got) = derived(show, preview, open);
                let case = format!("show {show}, preview {preview}, open {open}");
                assert_eq!(visible.contains(&t), show, "{case}");
                assert_eq!(p, (preview && open).then_some(t), "{case}");
                assert_eq!(subscribed, open, "{case}");
                let (streamed, only) = streamed_set(&visible, p);
                let shown = shown_set(&visible, p, subscribed);
                assert_eq!(got, (streamed, shown, only), "{case}: the functions");
                // The table: the active tab's terminal `u`, and `t`.
                let u = *visible.iter().find(|v| **v != t).unwrap_or(&t);
                let previewed = preview && open;
                let expected_streamed = match (show, previewed) {
                    (true, _) => vec![t],
                    (false, true) => vec![u, t],
                    (false, false) => vec![u],
                };
                let expected_shown = match (open, previewed) {
                    (true, true) => vec![t],
                    (true, false) => vec![],
                    (false, _) => expected_streamed.clone(),
                };
                let expected_only = (previewed && !show).then_some(t);
                assert_eq!(
                    got,
                    (expected_streamed, expected_shown, expected_only),
                    "{case}: the table"
                );
            }
        }
    }
}

/// Review focus 3, across windows: window 2 previews the terminal window 1
/// shows. Window 2 streams it as preview only and alone counts it as shown;
/// window 1's sets do not change, and they stay when the preview ends.
#[test]
fn a_preview_of_a_terminal_another_window_shows_leaves_that_window_as_it_was() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Default);
    let t = terms_of(&h, 1)[0];
    let own = terms_of(&h, 2)[0];
    let window_1 = sets(&h, 1);
    assert_eq!(window_1, (vec![t], vec![t], None));

    h.from(
        2,
        ClientMsg::SubscribeOverview { on: true },
        RouterHarness::at(0),
    );
    h.from(
        2,
        ClientMsg::Preview {
            term: Some(t.into()),
        },
        RouterHarness::at(0),
    );

    assert_eq!(sets(&h, 2), (vec![own, t], vec![t], Some(t)));
    assert_eq!(sets(&h, 1), window_1, "window 1's sets changed");

    h.from(2, ClientMsg::Preview { term: None }, RouterHarness::at(1));
    assert_eq!(sets(&h, 2), (vec![own], vec![], None));
    assert_eq!(sets(&h, 1), window_1, "window 1's sets changed");
}
