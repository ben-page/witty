//! The wheel over the tab bar through the window's own frames: the tab a
//! notch steps from while the window's tab picks wait for the server's
//! answer, and once the server has caught up (`Synced`).

use egui::{Event, Pos2, vec2};
use jetty_protocol::{ClientMsg, ServerMsg, TabId};

use super::super::ClientApp;
use super::super::test_support::{tabs, term, term_view};
use super::{step, tab_rect, two_tabs, with_tabs};
use crate::command::Command;

/// What the window sent since the last take: the tabs its `SelectTab`s
/// picked, in order, and the id of its last `Sync`.
#[derive(Debug, Default)]
struct Sent {
    picks: Vec<TabId>,
    sync: Option<u64>,
}

/// Takes what the window sent (see [`Sent`]).
fn sent(app: &mut ClientApp) -> Sent {
    let mut s = Sent::default();
    for m in app.take_sent() {
        match m {
            ClientMsg::SelectTab { tab } => s.picks.push(tab),
            ClientMsg::Sync { id } => s.sync = Some(id),
            _ => {}
        }
    }
    s
}

/// A plain wheel turn of `lines` lines: positive is up, toward the
/// previous tab.
fn lines(lines: f32) -> Event {
    Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, lines),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Moves the pointer to `at` and turns the wheel `n` lines there (positive
/// up); returns what the window sent.
fn turn(app: &mut ClientApp, at: Pos2, n: f32) -> Sent {
    step(app, vec![Event::PointerMoved(at)]);
    step(app, vec![lines(n)]);
    sent(app)
}

/// `n` one-tab tabs, tab `i` holding terminal `i`.
fn numbered(n: u64) -> Vec<(u64, u64)> {
    (1..=n).map(|i| (i, i)).collect()
}

/// The server shows `list` with the tab at index `active` active.
fn view(app: &mut ClientApp, list: &[(u64, u64)], active: u32) {
    app.deliver(ServerMsg::Workspace(tabs(list, active)));
}

/// The server has caught up with the window's `Sync` `id`, if one was sent.
fn synced(app: &mut ClientApp, id: Option<u64>) {
    if let Some(id) = id {
        app.deliver(ServerMsg::Synced { id });
    }
}

/// Spins the wheel `n` notches of `lines` each at `at`, one a frame, with
/// no answer; returns the tabs picked and the last `Sync` id.
fn spin(app: &mut ClientApp, at: Pos2, n: usize, lines: f32) -> Sent {
    let mut all = Sent::default();
    for _ in 0..n {
        let s = turn(app, at, lines);
        all.picks.extend(s.picks);
        all.sync = s.sync.or(all.sync);
    }
    all
}

fn id(i: u64) -> TabId {
    TabId::from(i)
}

#[test]
fn after_a_spin_answered_in_one_view_where_it_began_a_notch_steps_from_the_view() {
    let list = numbered(60);
    let mut app = with_tabs(&list);
    let at = tab_rect(&app, 0).center();
    // Sixteen notches down and sixteen up, with no answer read.
    let down = spin(&mut app, at, 16, -1.0);
    let up = spin(&mut app, at, 16, 1.0);
    assert_eq!(down.picks.len() + up.picks.len(), 32);
    // Every answer arrives in one view, which ends on tab 1, then the
    // server has caught up.
    view(&mut app, &list, 0);
    synced(&mut app, up.sync);
    assert_eq!(turn(&mut app, at, -1.0).picks, [id(2)]);
    // A click on tab 5, answered: a notch steps from it.
    app.run(Command::SelectTab(id(5)));
    let click = sent(&mut app);
    view(&mut app, &list, 4);
    synced(&mut app, click.sync);
    assert_eq!(turn(&mut app, at, -1.0).picks, [id(6)]);
}

#[test]
fn after_merged_views_and_synced_a_notch_steps_from_the_view() {
    let list = numbered(60);
    let mut app = with_tabs(&list);
    let at = tab_rect(&app, 0).center();
    spin(&mut app, at, 34, -1.0);
    // Clicks (or the palette) pick tabs 50, 51 and 52.
    for tab in [50, 51, 52] {
        app.run(Command::SelectTab(id(tab)));
    }
    let picks = sent(&mut app);
    // The answers arrive merged: tab 2, then tab 52; then the barrier.
    view(&mut app, &list, 1);
    view(&mut app, &list, 51);
    synced(&mut app, picks.sync);
    assert_eq!(turn(&mut app, at, -1.0).picks, [id(53)]);
    // A click on tab 10, answered: a notch steps from it.
    app.run(Command::SelectTab(id(10)));
    let click = sent(&mut app);
    view(&mut app, &list, 9);
    synced(&mut app, click.sync);
    assert_eq!(turn(&mut app, at, -1.0).picks, [id(11)]);
}

#[test]
fn a_new_tab_after_a_merged_spin_is_stepped_from() {
    let list = numbered(60);
    let mut app = with_tabs(&list);
    let at = tab_rect(&app, 0).center();
    let spun = spin(&mut app, at, 40, -1.0);
    let last_pick = *spun.picks.last().expect("the spin picked");
    let index = |t: TabId| {
        u32::try_from(list.iter().position(|&(i, _)| id(i) == t).expect("a tab")).expect("small")
    };
    // The answers arrive merged: tabs 2, 3 and 4, then the last pick; then
    // the barrier.
    for i in 1..=3 {
        view(&mut app, &list, i);
    }
    view(&mut app, &list, index(last_pick));
    synced(&mut app, spun.sync);
    // Ten notches, each answered.
    for _ in 0..10 {
        let s = turn(&mut app, at, -1.0);
        let &[pick] = s.picks.as_slice() else {
            panic!("one pick a notch: {s:?}");
        };
        view(&mut app, &list, index(pick));
        synced(&mut app, s.sync);
    }
    // Ctrl+T: the server makes a new tab 61 active.
    let more = numbered(61);
    app.add_term(term(61), term_view(80, 24, 0, 0));
    view(&mut app, &more, 60);
    assert_eq!(turn(&mut app, at, 1.0).picks, [id(60)]);
}

#[test]
fn a_next_tab_behind_a_long_spin_steps_from_the_keys_tab() {
    let list = numbered(60);
    let mut app = with_tabs(&list);
    let at = tab_rect(&app, 0).center();
    spin(&mut app, at, 40, -1.0);
    // Next Tab, from the tab the window shows (tab 1), picks tab 2.
    app.run(Command::CycleTab { forward: true });
    assert_eq!(sent(&mut app).picks, [id(2)]);
    // The server answers in order, a view each, up to tab 10.
    for i in 1..=9 {
        view(&mut app, &list, i);
    }
    assert_eq!(turn(&mut app, at, -1.0).picks, [id(3)]);
}

#[test]
fn a_key_pick_mid_spin_is_stepped_from() {
    let list = numbered(10);
    let mut app = with_tabs(&list);
    let at = tab_rect(&app, 0).center();
    assert_eq!(spin(&mut app, at, 3, -1.0).picks, [id(2), id(3), id(4)]);
    // A key picks tab 8; the server answers the wheel's first two.
    app.run(Command::SelectTab(id(8)));
    sent(&mut app);
    view(&mut app, &list, 1);
    view(&mut app, &list, 2);
    assert_eq!(turn(&mut app, at, -1.0).picks, [id(9)]);
}

#[test]
fn a_barrier_for_an_older_pick_leaves_a_newer_one() {
    let list = numbered(5);
    let mut app = with_tabs(&list);
    let at = tab_rect(&app, 0).center();
    app.run(Command::SelectTab(id(2)));
    let first = sent(&mut app);
    app.run(Command::SelectTab(id(3)));
    sent(&mut app);
    // The server has caught up with the first pick only.
    view(&mut app, &list, 1);
    synced(&mut app, first.sync);
    assert_eq!(turn(&mut app, at, -1.0).picks, [id(4)]);
}

#[test]
fn a_reconnect_ignores_a_barrier_from_before_it() {
    let list = numbered(5);
    let mut app = with_tabs(&list);
    let at = tab_rect(&app, 0).center();
    app.run(Command::SelectTab(id(2)));
    let before = sent(&mut app);
    // The server restarts; the new one shows the same tab ids.
    let peer = app.reconnect();
    for &(_, t) in &list {
        app.add_term(term(t), term_view(80, 24, 0, 0));
    }
    view(&mut app, &list, 0);
    app.run(Command::SelectTab(id(3)));
    peer.sent();
    // A barrier with the old connection's id answers nothing now.
    synced(&mut app, before.sync.or(Some(1)));
    assert_eq!(turn(&mut app, at, -1.0).picks, [id(4)]);
}

/// Moves the pointer to `at` and turns the wheel a notch down there;
/// returns the tabs picked.
fn notch_at(app: &mut ClientApp, at: Pos2) -> Vec<TabId> {
    let picks = turn(app, at, -1.0).picks;
    step(app, Vec::new());
    picks
}

#[test]
fn the_wheel_over_the_tab_bar_sends_select_tab() {
    let mut app = two_tabs();
    let over_tab = tab_rect(&app, 0).center();
    assert_eq!(notch_at(&mut app, over_tab), [id(2)]);

    // Over a pane, the wheel is the terminal's.
    let mut app = two_tabs();
    let (_, pane) = app.pane_rects(term(1));
    assert_eq!(notch_at(&mut app, pane.center()), []);

    // The settings dialog shields the bar.
    let mut app = two_tabs();
    app.run(Command::OpenSettings);
    for _ in 0..3 {
        step(&mut app, Vec::new());
    }
    assert!(app.dialog.is_open(), "the settings dialog is open");
    assert_eq!(notch_at(&mut app, over_tab), []);
}

#[test]
fn a_tab_the_window_selects_is_the_wheels_pick_until_the_server_catches_up() {
    let list = numbered(3);
    let mut app = with_tabs(&list);
    let over_tab = tab_rect(&app, 0).center();
    app.run(Command::SelectTab(id(2)));
    let pick = sent(&mut app);
    assert_eq!(pick.picks, [id(2)]);
    assert!(pick.sync.is_some(), "a Sync follows the SelectTab");
    // The server has not caught up: tab 1 is still active, and a notch
    // steps from tab 2.
    assert_eq!(notch_at(&mut app, over_tab), [id(3)]);

    // A tab that is gone is not sent, so it is not a pick: the notch steps
    // from tab 2.
    let mut app = with_tabs(&list);
    app.run(Command::SelectTab(id(2)));
    sent(&mut app);
    app.run(Command::SelectTab(id(9)));
    assert_eq!(app.take_sent(), Vec::<ClientMsg>::new());
    assert_eq!(notch_at(&mut app, over_tab), [id(3)]);
}

#[test]
fn once_the_server_catches_up_a_change_it_made_is_stepped_from() {
    let list = numbered(4);
    let mut app = with_tabs(&list);
    let over_tab = tab_rect(&app, 0).center();
    // Keys pick tab 2, then tab 3, with the pointer off the bar; the
    // server answers each and catches up.
    for (tab, active) in [(2, 1), (3, 2)] {
        app.run(Command::SelectTab(id(tab)));
        let s = sent(&mut app);
        view(&mut app, &list, active);
        synced(&mut app, s.sync);
    }
    assert_eq!(app.windows.unsynced_tab_pick(), None);
    // Another client makes tab 2 active: a notch down steps from it.
    view(&mut app, &list, 1);
    assert_eq!(notch_at(&mut app, over_tab), [id(3)]);
}

#[test]
fn a_tab_pick_the_connection_drops_is_not_a_pick() {
    let mut app = with_tabs(&numbered(3));
    // The connection has ended; the window has not taken its end yet.
    app.peer().end(crate::conn::ConnState::ServerGone);
    app.run(Command::SelectTab(id(2)));
    assert_eq!(app.take_sent(), Vec::<ClientMsg>::new());
    assert_eq!(app.windows.unsynced_tab_pick(), None);
}

#[test]
fn resetting_the_windows_forgets_the_pick() {
    let mut app = with_tabs(&numbered(3));
    app.run(Command::SelectTab(id(2)));
    assert_eq!(app.windows.unsynced_tab_pick(), Some(id(2)));
    // A reconnect: the new server's ids mean nothing.
    app.reset_windows();
    assert_eq!(app.windows.unsynced_tab_pick(), None);
}

#[test]
fn another_workspace_shown_forgets_the_pick() {
    let list = numbered(3);
    let mut app = with_tabs(&list);
    let over_tab = tab_rect(&app, 0).center();
    app.run(Command::SelectTab(id(2)));
    sent(&mut app);
    // The window switches to a workspace whose tabs have the same ids,
    // tab 1 active.
    let mut other = tabs(&list, 0);
    other.id = jetty_protocol::WorkspaceId::from(9);
    app.deliver(ServerMsg::Workspace(other));
    assert_eq!(app.windows.unsynced_tab_pick(), None);
    assert_eq!(notch_at(&mut app, over_tab), [id(2)]);
}
