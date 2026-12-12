//! The Overview preview's hold on its terminal's size, through the real
//! `ClientApp` and its frames (see `test_support`'s `frame`): the
//! preview resizes the terminal to its fit while it has the keyboard, the
//! pane pass leaves a held terminal alone, and every end of the hold gives
//! the terminal its pane's size back (or tells the server, for a terminal
//! outside this window's workspace).

use egui::{Key, Modifiers, Rect, pos2};
use jetty_core::grid_dims;
use jetty_protocol::{
    AttachTo, ClientMsg, LayoutNode, OverviewRequest, OverviewTab, OverviewView, OverviewWorkspace,
    ServerMsg, SplitDir, StatusView, TabId, TabView, TerminalId, WindowId, WorkspaceId,
};

use super::ClientApp;
use super::empty_window::EmptyWindow;
use super::overview_tests::{jetty_view, overview_term, with_overview};
use super::test_support::{AREA, CELL_PX, FrameIn, split, term};
use crate::overview::{Focus, GroupBy, Row};
use crate::test_events::press_with;

/// The grid size a rect of points holds (one pixel per point in tests).
fn dims(r: Rect) -> (u16, u16) {
    let px = jetty_core::Rect {
        x: 0.0,
        y: 0.0,
        w: r.width(),
        h: r.height(),
    };
    grid_dims(px, CELL_PX.0, CELL_PX.1)
}

/// `t`'s pane grid size.
pub(super) fn pane_size(app: &ClientApp, t: TerminalId) -> (u16, u16) {
    dims(app.pane_rects(t).0)
}

/// The preview's fit: the grid size of its grid rect over [`AREA`].
fn preview_fit(app: &ClientApp) -> (u16, u16) {
    fit_in(app, AREA)
}

/// The preview's fit in a window of `screen`.
fn fit_in(app: &ClientApp, screen: Rect) -> (u16, u16) {
    dims(app.overview_layout(screen, screen).expect("open").1)
}

pub(super) fn resize(t: TerminalId, (cols, rows): (u16, u16)) -> ClientMsg {
    ClientMsg::Resize {
        term: t,
        cols,
        rows,
    }
}

/// The sent messages about terminal sizes: resizes and releases.
pub(super) fn size_msgs(sent: Vec<ClientMsg>) -> Vec<ClientMsg> {
    sent.into_iter()
        .filter(|m| {
            matches!(
                m,
                ClientMsg::Resize { .. } | ClientMsg::ReleasePreviewSize { .. }
            )
        })
        .collect()
}

/// A workspace `other` with terminal 9, shown in window 2 (not this one).
pub(super) fn other_workspace() -> OverviewWorkspace {
    let mut tab = OverviewTab::default();
    tab.id = TabId::from(12);
    tab.terminals = [overview_term(term(9), StatusView::Idle)].into();
    let mut other = OverviewWorkspace::default();
    other.id = WorkspaceId::from(98);
    other.name = jetty_protocol::WireName::cut("other");
    other.window = Some(WindowId::from(2));
    other.tabs = [tab].into();
    other
}

/// Selects `t`'s row in the Overview, so the preview shows `t`.
pub(super) fn select_term(app: &mut ClientApp, t: TerminalId) {
    let ov = app.overview.as_mut().expect("open");
    // Grouped by workspace every terminal has a row (by status the idle
    // ones fold away).
    ov.set_group(GroupBy::Workspace);
    app.refresh_overview();
    let ov = app.overview.as_mut().expect("open");
    let row = ov
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id, .. } if *id == t))
        .expect("the terminal's row");
    ov.select(row);
    assert_eq!(app.previewed(), Some(t));
}

/// Moves the Overview's keys to `focus` as the user does: a frame with
/// Ctrl+Tab, or Ctrl+Shift+Tab when `focus` is the previous one.
pub(super) fn set_focus(app: &mut ClientApp, focus: Focus) {
    let now = app.overview.as_ref().expect("open").focus();
    if now == focus {
        return;
    }
    let mods = if now.next() == focus {
        Modifiers::CTRL
    } else {
        Modifiers::CTRL | Modifiers::SHIFT
    };
    app.frame(FrameIn::new(vec![press_with(Key::Tab, mods)]).after(0.1));
    assert_eq!(app.overview.as_ref().expect("open").focus(), focus);
}

/// [`with_overview`] (terminals 1 and 2, the Overview open previewing 1)
/// after one more window frame. `with_overview`'s frames ran the pane pass,
/// which sent both panes' sizes, so this one sends none.
fn with_preview() -> ClientApp {
    let mut app = with_overview();
    select_term(&mut app, term(1));
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(size_msgs(app.take_sent()), vec![]);
    app
}

/// [`with_preview`] with the keyboard in the preview for one frame: the
/// preview holds terminal 1.
pub(super) fn held() -> ClientApp {
    let mut app = with_preview();
    set_focus(&mut app, Focus::Preview);
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();
    assert!(app.preview_hold.is_some(), "the preview holds terminal 1");
    app
}

#[test]
fn focusing_the_preview_resizes_to_its_fit() {
    let mut app = with_preview();
    let fit = preview_fit(&app);
    let pane = pane_size(&app, term(1));
    assert!(fit.0 < pane.0, "fit {fit:?}, pane {pane:?}");

    set_focus(&mut app, Focus::Preview);
    app.frame(FrameIn::idle().after(0.1));
    // The frame also reports terminal 1 gaining the keyboard.
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(1), fit)]);
    assert_eq!(app.preview_hold, Some((term(1), fit)));
}

#[test]
fn the_pane_pass_leaves_a_held_terminal_alone() {
    let mut app = held();
    // The panes change size under the Overview (the split moves): terminal
    // 2's goes out, terminal 1 keeps the preview's.
    let mut ws = split(SplitDir::Right, term(1), term(2));
    ws.tabs[0].layout.nodes = [
        LayoutNode::Split {
            dir: SplitDir::Right,
            ratio: 0.3,
        },
        LayoutNode::Leaf(term(1)),
        LayoutNode::Leaf(term(2)),
    ]
    .into();
    app.show(ws);
    for _ in 0..2 {
        app.frame(FrameIn::idle().after(0.1));
    }
    let two = pane_size(&app, term(2));
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(2), two)]);
}

#[test]
fn leaving_the_preview_restores_the_pane_size() {
    let mut app = held();
    set_focus(&mut app, Focus::List);
    app.frame(FrameIn::idle().after(0.1));
    let pane = pane_size(&app, term(1));
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(1), pane)]);
    assert_eq!(app.preview_hold, None);
}

#[test]
fn closing_the_overview_restores_the_pane_size() {
    let mut app = held();
    app.close_overview();
    app.frame(FrameIn::idle().after(0.1));
    let pane = pane_size(&app, term(1));
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(1), pane)]);
    assert_eq!(app.preview_hold, None);
}

#[test]
fn releasing_another_windows_terminal_sends_release() {
    let mut app = with_preview();
    // Window 2's workspace, with terminal 9: outside this window's.
    let mut view = jetty_view(&app);
    view.workspaces
        .try_push(other_workspace())
        .expect("within the cap");
    app.overview_view(view);
    app.refresh_overview();
    select_term(&mut app, term(9));
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();
    let fit = preview_fit(&app);

    set_focus(&mut app, Focus::Preview);
    app.frame(FrameIn::idle().after(0.1));
    set_focus(&mut app, Focus::List);
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(
        size_msgs(app.take_sent()),
        vec![
            resize(term(9), fit),
            ClientMsg::ReleasePreviewSize { term: term(9) }
        ]
    );
    assert_eq!(app.preview_hold, None);
}

#[test]
fn size_released_resends_the_pane_size() {
    let mut app = with_preview();
    app.inbox.push(ServerMsg::SizeReleased { term: term(1) });
    app.drain();
    app.frame(FrameIn::idle().after(0.1));
    app.frame(FrameIn::idle().after(0.1));
    let pane = pane_size(&app, term(1));
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(1), pane)]);
}

#[test]
fn reconnect_forgets_the_hold() {
    let mut app = held();
    let old = app.peer();
    old.sent();
    app.reconnect();
    assert_eq!(app.preview_hold, None);
    assert_eq!(old.sent(), [], "nothing to the old server");

    app.show(split(SplitDir::Right, term(1), term(2)));
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(
        size_msgs(app.take_sent()),
        vec![
            resize(term(1), pane_size(&app, term(1))),
            resize(term(2), pane_size(&app, term(2)))
        ]
    );
}

#[test]
fn an_overview_window_holds_and_releases_on_close() {
    // `jetty --overview`: no workspace, so every terminal is another
    // window's.
    let mut app = ClientApp::for_test();
    app.empty = EmptyWindow::new(&AttachTo::Overview);
    app.open_overview(OverviewRequest::Show);
    let mut view = OverviewView::default();
    view.workspaces = [other_workspace()].into();
    app.overview_view(view);
    app.refresh_overview();
    select_term(&mut app, term(9));
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();
    // With no workspace the overlay lies in the panes' area, under the
    // menu bar: the area the frame laid out.
    let area = app.mirror.area();
    assert!(area.top() > AREA.top(), "under the menu bar: {area:?}");
    let fit = dims(app.overview_layout(AREA, area).expect("open").1);

    set_focus(&mut app, Focus::Preview);
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(9), fit)]);
    // Closing the overlay closes this window.
    app.close_overlay(false);
    eframe::App::on_exit(&mut app);
    assert_eq!(
        size_msgs(app.take_sent()),
        vec![ClientMsg::ReleasePreviewSize { term: term(9) }]
    );
}

#[test]
fn a_new_fit_during_the_hold_is_sent() {
    let mut app = held();
    let smaller = Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 700.0));
    let fit = fit_in(&app, smaller);
    assert_ne!(fit, preview_fit(&app));
    app.frame(FrameIn::idle().after(0.1).screen(smaller));
    // The panes are laid out in the smaller window too: terminal 2's new
    // size goes out after the held terminal's fit.
    assert_eq!(
        size_msgs(app.take_sent()),
        vec![
            resize(term(1), fit),
            resize(term(2), pane_size(&app, term(2)))
        ]
    );
    assert_eq!(app.preview_hold, Some((term(1), fit)));
}

#[test]
fn moving_the_selection_ends_the_old_hold_before_the_new_one() {
    let mut app = with_preview();
    let mut view = jetty_view(&app);
    view.workspaces
        .try_push(other_workspace())
        .expect("within the cap");
    app.overview_view(view);
    app.refresh_overview();
    select_term(&mut app, term(9));
    app.frame(FrameIn::idle().after(0.1));
    set_focus(&mut app, Focus::Preview);
    app.frame(FrameIn::idle().after(0.1));
    let fit = preview_fit(&app);
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(9), fit)]);

    // The keyboard stays in the preview as the selection moves: 9 is
    // released before 1 takes the preview's size.
    select_term(&mut app, term(1));
    set_focus(&mut app, Focus::Preview);
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(
        size_msgs(app.take_sent()),
        vec![
            ClientMsg::ReleasePreviewSize { term: term(9) },
            resize(term(1), fit)
        ]
    );

    // And back: 1 is let go (the pane pass sends its pane size, after the
    // new hold's resize in the same frame).
    select_term(&mut app, term(9));
    set_focus(&mut app, Focus::Preview);
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(
        size_msgs(app.take_sent()),
        vec![
            resize(term(9), fit),
            resize(term(1), pane_size(&app, term(1)))
        ]
    );
}

#[test]
fn size_released_during_this_windows_hold_resends_the_fit() {
    // This window's preview holds its terminal 1; another window's preview
    // took 1 and let go: 1 is at that window's fit, so the hold sends again.
    let mut app = held();
    let fit = preview_fit(&app);
    app.inbox.push(ServerMsg::SizeReleased { term: term(1) });
    app.drain();
    app.frame(FrameIn::idle().after(0.1));
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(1), fit)]);
    assert_eq!(app.preview_hold, Some((term(1), fit)));
}

/// A window with two tabs: the shown one splits terminals 1 and 2, the
/// other holds terminal 3, shown once (so its size was sent) and then
/// left; the Overview is open, grouped by workspace, previewing 3.
/// Returns the app and terminal 3's last-sent size.
fn with_hidden_tab() -> (ClientApp, (u16, u16)) {
    let mut app = ClientApp::for_test();
    let mut ws = split(SplitDir::Right, term(1), term(2));
    let mut tab = TabView::default();
    tab.layout.nodes = [LayoutNode::Leaf(term(3))].into();
    tab.focused = term(3);
    ws.tabs.try_push(tab).expect("within the cap");
    ws.active_tab = 1;
    app.show(ws.clone());
    app.frame(FrameIn::idle().after(0.1));
    let three = pane_size(&app, term(3));
    ws.active_tab = 0;
    app.show(ws);
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();

    app.open_overview(OverviewRequest::Show);
    let mut view = jetty_view(&app);
    let mut other = OverviewTab::default();
    other.id = TabId::from(13);
    other.terminals = [overview_term(term(3), StatusView::Idle)].into();
    view.workspaces[0]
        .tabs
        .try_push(other)
        .expect("within the cap");
    app.overview_view(view);
    app.refresh_overview();
    select_term(&mut app, term(3));
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();
    (app, three)
}

#[test]
fn a_hidden_tabs_terminal_gets_its_last_size_back() {
    let (mut app, three) = with_hidden_tab();
    set_focus(&mut app, Focus::Preview);
    app.frame(FrameIn::idle().after(0.1));
    let fit = preview_fit(&app);
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(3), fit)]);

    set_focus(&mut app, Focus::List);
    app.frame(FrameIn::idle().after(0.1));
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(3), three)]);
}

#[test]
fn size_released_resends_a_hidden_tabs_last_size() {
    let (mut app, three) = with_hidden_tab();
    app.inbox.push(ServerMsg::SizeReleased { term: term(3) });
    app.drain();
    app.frame(FrameIn::idle().after(0.1));
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(size_msgs(app.take_sent()), vec![resize(term(3), three)]);
}
