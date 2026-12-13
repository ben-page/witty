//! Review focus 2 and 3 of the `Connections` cut: an empty window that takes
//! a workspace, and the derived sets. Focus 1 is in `overflow_tests`.

use jetty_core::{TerminalId, WindowId, WorkspaceId};
use jetty_protocol::{
    AttachTo, ClientMsg, ClientPrefs, ServerMsg, WindowModeView, WorkspaceTarget,
};

use super::connection::{shown_set, streamed_set};
use crate::ServerConfig;
use crate::router::test_support::{LIVENESS, RouterHarness};

/// What a window streams, counts as shown, and streams as preview only.
type Sets = (Vec<TerminalId>, Vec<TerminalId>, Option<TerminalId>);

/// What a window shows, its preview, and whether its Overview is open.
type Inputs = (Vec<TerminalId>, Option<TerminalId>, bool);

pub(super) fn w(n: u64) -> WindowId {
    WindowId::from(n)
}

pub(super) fn ms(d: std::time::Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("an interval in range")
}

/// Whether the router has a connection `n`, of any kind, marked overflowed
/// or not.
pub(super) fn connected(h: &RouterHarness, n: u64) -> bool {
    h.r.connections.any(w(n)).is_some()
}

/// The workspace window `n` shows.
pub(super) fn workspace_of(h: &RouterHarness, n: u64) -> WorkspaceId {
    h.r.connections.workspace_of(w(n)).expect("a window")
}

/// The terminals of window `n`'s workspace.
pub(super) fn terms_of(h: &RouterHarness, n: u64) -> Vec<TerminalId> {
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

/// A window's focus is stamped with its turn's `now`: nothing in a turn
/// reads the clock.
#[test]
fn focus_is_stamped_with_the_turns_now() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(1, AttachTo::Default);

    h.from(
        1,
        ClientMsg::WindowFocused { focused: true },
        RouterHarness::at(7),
    );

    let at = h.r.connections.get(w(1)).expect("window 1").focus.at;
    assert_eq!(at, Some(RouterHarness::at(7).at));
}

/// Whether window `n` consumes terminal `t`'s damage as `primary` says by
/// the time the router queues its next view while handling `msg` from
/// window `from`: `n`'s view slot is held meanwhile, so a router that queues
/// the view first waits there. Bounded by [`LIVENESS`].
fn routed_before_the_view(
    h: &mut RouterHarness,
    n: u64,
    t: TerminalId,
    (from, msg): (u64, ClientMsg),
    primary: bool,
) -> bool {
    let damage = std::sync::Arc::clone(&h.r.connections.get(w(n)).expect("a window").link.damage);
    let latest = h.latest(n).expect("the window's inbox");
    std::thread::scope(|s| {
        let held = latest.hold();
        let router = s.spawn(|| h.from(from, msg, RouterHarness::at(1)));
        let deadline = std::time::Instant::now() + LIVENESS;
        let in_time = loop {
            if damage.is_primary(t) == primary {
                break true;
            }
            if std::time::Instant::now() >= deadline {
                break false;
            }
            std::thread::yield_now();
        };
        drop(held);
        router.join().expect("the router's turn");
        in_time
    })
}

/// Window `n`'s last view, of those queued since the last look.
fn last_view(h: &mut RouterHarness, n: u64) -> jetty_protocol::WorkspaceView {
    let view = h.sent(n).into_iter().rev().find_map(|m| match m {
        ServerMsg::Workspace(v) => Some(v),
        _ => None,
    });
    view.expect("a view")
}

/// A window whose Overview previews a terminal of its own workspace, which
/// then leaves the workspace, stops consuming the terminal's damage before
/// its view without the terminal is queued (#483). Its session asks whether
/// it consumes the damage as it snapshots, so the first update it writes
/// after that view must be full: the window no longer holds a copy, so the
/// preview's screen starts from nothing.
#[test]
fn a_previewed_terminal_that_leaves_the_workspace_is_handed_over_before_the_view() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(1, AttachTo::Default);
    let at = RouterHarness::at;
    h.from(
        1,
        ClientMsg::SetPrefs(ClientPrefs {
            window_mode: WindowModeView::Switcher,
            auto_workspace_per_repo: false,
        }),
        at(0),
    );
    h.from(1, ClientMsg::NewTab { cwd_from: None }, at(0));
    let ws = workspace_of(&h, 1);
    let tab = h.r.model.workspace(ws).expect("workspace").tabs[1].id;
    let (visible, _, _) = inputs(&h, 1);
    let t = visible[0];
    h.from(1, ClientMsg::SubscribeOverview { on: true }, at(0));
    h.from(
        1,
        ClientMsg::Preview {
            term: Some(t.into()),
        },
        at(0),
    );
    let damage = &h.r.connections.get(w(1)).expect("window 1").link.damage;
    assert!(
        damage.is_primary(t),
        "window 1 consumes its own terminal's damage"
    );

    let moved = ClientMsg::MoveTabToWorkspace {
        tab: tab.into(),
        to: WorkspaceTarget::New,
    };
    assert!(
        routed_before_the_view(&mut h, 1, t, (1, moved), false),
        "window 1 still consumed the damage of a terminal its queued view no longer shows"
    );
    assert!(!terms_of(&h, 1).contains(&t), "the tab left window 1");
    assert_eq!(
        sets(&h, 1).2,
        Some(t),
        "window 1 streams it as preview only"
    );
    let view = last_view(&mut h, 1);
    assert!(view.terminals.iter().all(|v| TerminalId::from(v.id) != t));
}

/// The other way (#483): a terminal that another window shows, previewed by
/// window 1, joins window 1's workspace. Window 1 consumes its damage by the
/// time its view with the terminal is queued, so its session's next update
/// of it is full (becoming the consumer forces one): before the view it goes
/// to the preview's screen, which the window adopts as its copy at the view;
/// after it, to the window's copy.
#[test]
fn a_previewed_terminal_that_joins_the_workspace_is_handed_over_before_the_view() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    let at = RouterHarness::at;
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Default);
    // Window 2 keeps a tab once `t`'s tab leaves.
    h.from(2, ClientMsg::NewTab { cwd_from: None }, at(0));
    let ws2 = workspace_of(&h, 2);
    let tab = h.r.model.workspace(ws2).expect("workspace").tabs[1].id;
    let (visible, _, _) = inputs(&h, 2);
    let t = visible[0];
    h.from(1, ClientMsg::SubscribeOverview { on: true }, at(0));
    h.from(
        1,
        ClientMsg::Preview {
            term: Some(t.into()),
        },
        at(0),
    );
    assert_eq!(
        sets(&h, 1).2,
        Some(t),
        "window 1 streams it as preview only"
    );
    let damage = &h.r.connections.get(w(1)).expect("window 1").link.damage;
    assert!(!damage.is_primary(t), "window 2 consumes its damage");
    let _ = h.sent(1);

    let moved = ClientMsg::MoveTabToWorkspace {
        tab: tab.into(),
        to: WorkspaceTarget::Existing(workspace_of(&h, 1).into()),
    };
    assert!(
        routed_before_the_view(&mut h, 1, t, (2, moved), true),
        "window 1 did not consume the damage of a terminal its queued view shows"
    );
    assert!(
        inputs(&h, 1).0.contains(&t),
        "the tab is active in window 1"
    );
    assert_eq!(sets(&h, 1).2, None, "window 1 shows what it previews");
    let view = last_view(&mut h, 1);
    assert!(view.terminals.iter().any(|v| TerminalId::from(v.id) == t));
}

fn jetty_modes(sent: &[jetty_protocol::ServerMsg]) -> Vec<bool> {
    sent.iter()
        .filter_map(|m| match m {
            jetty_protocol::ServerMsg::JettyMode { on } => Some(*on),
            _ => None,
        })
        .collect()
}

#[test]
fn jetty_mode_reaches_every_window_and_later_ones() {
    let mut h = RouterHarness::new(crate::router::test_support::config());
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Overview);
    h.attach(3, AttachTo::Tray);
    for n in 1..=3 {
        assert!(jetty_modes(&h.sent(n)).is_empty(), "none before a set: {n}");
    }
    h.from(
        1,
        ClientMsg::SetJettyMode { on: false },
        RouterHarness::at(0),
    );
    assert_eq!(jetty_modes(&h.sent(1)), [false]);
    assert_eq!(jetty_modes(&h.sent(2)), [false]);
    assert_eq!(jetty_modes(&h.sent(3)), Vec::<bool>::new());
    h.attach(4, AttachTo::Default);
    assert_eq!(jetty_modes(&h.sent(4)), [false]);
    h.attach(5, AttachTo::Overview);
    assert_eq!(jetty_modes(&h.sent(5)), [false]);
    // Set from an empty window (the Overview's), it reaches every window too.
    h.from(
        2,
        ClientMsg::SetJettyMode { on: true },
        RouterHarness::at(0),
    );
    for n in [1, 2, 4, 5] {
        assert_eq!(jetty_modes(&h.sent(n)), [true], "window {n}");
    }
    assert_eq!(jetty_modes(&h.sent(3)), Vec::<bool>::new(), "not the tray");
}

#[test]
fn every_window_ends_on_the_last_value_the_server_saw() {
    let mut h = RouterHarness::new(crate::router::test_support::config());
    h.attach(1, AttachTo::Default);
    h.attach(2, AttachTo::Overview);
    h.from(
        1,
        ClientMsg::SetJettyMode { on: false },
        RouterHarness::at(0),
    );
    h.from(
        2,
        ClientMsg::SetJettyMode { on: true },
        RouterHarness::at(0),
    );
    assert_eq!(jetty_modes(&h.sent(1)).last(), Some(&true));
    assert_eq!(jetty_modes(&h.sent(2)).last(), Some(&true));
}
