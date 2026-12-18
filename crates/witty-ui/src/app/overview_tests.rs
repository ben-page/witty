//! The Overview sheet's pointer and dismissal through the real `ClientApp`
//! and real egui passes (see `test_support`): a click on the scrim closes
//! the sheet, a click inside it does not, Clear all sends `MarkAllSeen`, and
//! a click or Escape that dismisses a menu leaves the sheet open. `opening`
//! tests where the list is when the Overview opens.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{Event, Id, Key, LayerId, Modifiers, Order, PointerButton, Popup, Pos2, Rect, pos2};
use witty_core::grid_dims;
use witty_protocol::{
    ClientMsg, CrashProtectionOffView, LayoutNode, OverviewRequest, OverviewTab, OverviewTerminal,
    OverviewView, OverviewWorkspace, SplitDir, StatusView, TabId, TerminalId, WindowId,
    WorkspaceId,
};

use super::ClientApp;
use super::test_support::{AREA, CELL_PX, FrameIn, callback_rects, split, term, term_view};
use crate::mirror::test_views::update;
use crate::overview::{CARD_GAP, GroupBy, KeyboardAt, Row, SEEN_DWELL, frame};
use crate::test_events::press_with;

mod opening;

/// The grid size a rect of points holds (one pixel per point in tests).
fn dims(r: Rect) -> (u16, u16) {
    let px = witty_core::Rect {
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

pub(super) fn resize(t: TerminalId, (cols, rows): (u16, u16)) -> ClientMsg {
    ClientMsg::Resize {
        term: t,
        cols,
        rows,
    }
}

/// The sent messages about terminal sizes.
pub(super) fn size_msgs(sent: Vec<ClientMsg>) -> Vec<ClientMsg> {
    sent.into_iter()
        .filter(|m| matches!(m, ClientMsg::Resize { .. }))
        .collect()
}

/// A workspace `other` with terminal 9, shown in window 2 (not this one).
pub(super) fn other_workspace() -> OverviewWorkspace {
    let mut tab = OverviewTab::default();
    tab.id = TabId::from(12);
    tab.terminals = [overview_term(term(9), StatusView::Idle)].into();
    let mut other = OverviewWorkspace::default();
    other.id = WorkspaceId::from(98);
    other.name = witty_protocol::WireName::cut("other");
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

/// Moves the Overview's keys to `to` as the user does: a frame with
/// Ctrl+Tab, or Ctrl+Shift+Tab when `to` is the previous one.
pub(super) fn move_keyboard(app: &mut ClientApp, to: KeyboardAt) {
    let now = app.overview.as_ref().expect("open").keyboard();
    if now == to {
        return;
    }
    let mods = if now.next() == to {
        Modifiers::CTRL
    } else {
        Modifiers::CTRL | Modifiers::SHIFT
    };
    app.frame(FrameIn::new(vec![press_with(Key::Tab, mods)]).after(0.1));
    assert_eq!(app.overview.as_ref().expect("open").keyboard(), to);
}

/// [`with_overview`] (terminals 1 and 2, the Overview open previewing 1)
/// after one more window frame. `with_overview`'s frames ran the pane pass,
/// which sent both panes' sizes, so this one sends none.
pub(super) fn with_preview() -> ClientApp {
    let mut app = with_overview();
    select_term(&mut app, term(1));
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(size_msgs(app.take_sent()), vec![]);
    app
}

#[test]
fn focusing_the_preview_sends_no_resize() {
    let mut app = with_preview();
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::idle().after(0.1));
    // The frame also reports terminal 1 gaining the keyboard.
    let sent = app.take_sent();
    assert_eq!(size_msgs(sent.clone()), vec![], "{sent:?}");
}

/// Whether `sent` holds a press of Ctrl+Shift+V typed into terminal 1.
fn paste_chord_typed(sent: &[ClientMsg]) -> bool {
    sent.iter().any(|m| {
        matches!(m, ClientMsg::Key { term: t, event }
            if *t == term(1)
                && event.kind == witty_protocol::KeyKind::Press
                && event.key == witty_protocol::KeyCode::Char('v'))
    })
}

/// A frame with a press and release of the Paste chord.
fn paste_chord() -> FrameIn {
    let mods = Modifiers::CTRL | Modifiers::SHIFT;
    FrameIn::new(vec![
        press_with(Key::V, mods),
        crate::test_events::release(Key::V, mods),
    ])
    .after(0.1)
}

#[test]
fn witty_mode_reaches_the_open_overview_s_preview() {
    let mut app = with_preview();
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.take_sent();
    // Turned off from another window: the preview types the Paste chord.
    app.deliver(witty_protocol::ServerMsg::WittyMode { on: false });
    app.frame(paste_chord());
    let sent = app.take_sent();
    assert!(paste_chord_typed(&sent), "{sent:?}");
    // A reload while off keeps it typed.
    let mut reloaded = app.settings.get().clone();
    reloaded
        .keys
        .0
        .insert("toggle_witty_mode".to_owned(), "f9".to_owned());
    app.on_settings_loaded(reloaded, &[]);
    app.frame(paste_chord());
    let sent = app.take_sent();
    assert!(paste_chord_typed(&sent), "{sent:?}");
    // Opened while off, it types it too.
    app.close_overview();
    app.open_overview(OverviewRequest::Show);
    let view = witty_view(&app);
    app.overview_view(view);
    select_term(&mut app, term(1));
    app.frame(FrameIn::idle().after(0.1));
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.take_sent();
    app.frame(paste_chord());
    let sent = app.take_sent();
    assert!(paste_chord_typed(&sent), "{sent:?}");
    // On again: the chord asks for the clipboard instead.
    app.deliver(witty_protocol::ServerMsg::WittyMode { on: true });
    let out = app.frame(paste_chord());
    let sent = app.take_sent();
    assert!(!paste_chord_typed(&sent), "{sent:?}");
    let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(
        commands.contains(&egui::ViewportCommand::RequestPaste),
        "a paste was requested: {commands:?}"
    );
}

#[test]
fn ctrl_f_opens_file_from_the_preview_and_searches_from_the_list() {
    use crate::menus::mode::MenuBarMode;
    let ctrl_f = || FrameIn::new(vec![press_with(Key::F, Modifiers::CTRL)]).after(0.1);
    let mut app = with_preview();
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.take_sent();
    // Over the preview Ctrl+F is the menu chord, as over a pane.
    app.frame(ctrl_f());
    let open = app.mode.menu().map(|m| m.mode.clone());
    assert_eq!(open, Some(MenuBarMode::Open(vec![0])), "File is open");
    let sent = app.take_sent();
    assert!(
        !sent.iter().any(|m| matches!(m, ClientMsg::Key { .. })),
        "nothing typed into the preview: {sent:?}"
    );
    app.end_mode();
    // From the list it goes to the search box.
    move_keyboard(&mut app, KeyboardAt::List);
    app.frame(ctrl_f());
    assert!(app.mode.menu().is_none(), "no menu from the list");
    let ov = app.overview.as_ref().expect("open");
    assert!(ov.searching(), "the search box has the keys");
}

#[test]
fn the_toggle_works_under_the_overview() {
    let toggle = |repeat| {
        crate::test_events::key_event(Key::L, true, repeat, Modifiers::CTRL | Modifiers::SHIFT)
    };
    let flips = |sent: &[ClientMsg]| {
        sent.iter()
            .filter(|m| matches!(m, ClientMsg::SetWittyMode { .. }))
            .count()
    };
    let mut app = with_preview();
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.take_sent();
    // Held: one flip, nothing typed into the previewed terminal.
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    app.frame(
        FrameIn::new(vec![
            toggle(false),
            toggle(true),
            toggle(true),
            crate::test_events::release(Key::L, ctrl_shift),
        ])
        .after(0.1),
    );
    assert!(!app.witty_mode);
    let sent = app.take_sent();
    assert_eq!(flips(&sent), 1, "{sent:?}");
    assert!(
        !sent.iter().any(|m| matches!(m, ClientMsg::Key { .. })),
        "{sent:?}"
    );
    // Off, from the list: on again.
    move_keyboard(&mut app, KeyboardAt::List);
    app.take_sent();
    app.frame(FrameIn::new(vec![toggle(false)]).after(0.1));
    assert!(app.witty_mode);
    assert_eq!(flips(&app.take_sent()), 1);
    assert!(app.overview.is_some(), "the Overview stays open");
}

#[test]
fn the_pane_pass_sends_its_own_size_while_its_terminal_is_previewed() {
    let mut app = with_preview();
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();
    // The panes change size under the Overview (the split moves): both
    // terminals' sizes go out, terminal 1's, which the preview shows, too.
    let mut ws = split(SplitDir::Right, term(1), term(2));
    ws.tabs[0].layout_mut().expect("terminal tab").nodes = [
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
    let (one, two) = (pane_size(&app, term(1)), pane_size(&app, term(2)));
    assert_eq!(
        size_msgs(app.take_sent()),
        vec![resize(term(1), one), resize(term(2), two)]
    );
}

/// A spot on the scrim, outside the sheet.
const ON_SCRIM: Pos2 = pos2(20.0, 20.0);

pub(super) fn overview_term(id: TerminalId, status: StatusView) -> OverviewTerminal {
    let mut t = OverviewTerminal::default();
    t.view.id = id;
    t.view.status = status;
    t.title = witty_protocol::WireName::cut("zsh");
    t
}

/// A window showing terminals 1 and 2 side by side, with the Overview open
/// over it and a view listing both (terminal 2 Done, so Clear all shows),
/// drawn twice so egui knows the sheet's widgets.
pub(super) fn with_overview() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    app.open_overview(OverviewRequest::Show);
    let view = witty_view(&app);
    app.overview_view(view);
    app.refresh_overview();
    for _ in 0..2 {
        app.frame(FrameIn::new(vec![]).after(0.1));
    }
    app.take_sent();
    app
}

/// The view of [`with_overview`]: its workspace `witty`, shown here, with
/// terminals 1 and 2 (2 Done).
pub(super) fn witty_view(app: &ClientApp) -> OverviewView {
    let mut tab = OverviewTab::default();
    tab.id = TabId::from(10);
    tab.title = witty_protocol::WireName::cut("zsh");
    tab.terminals = [
        overview_term(term(1), StatusView::Idle),
        overview_term(term(2), StatusView::Done),
    ]
    .into();
    let mut ws = OverviewWorkspace::default();
    ws.id = app.mirror.workspace().expect("a workspace").id;
    ws.name = witty_protocol::WireName::cut("witty");
    ws.window = Some(WindowId::from(1));
    ws.tabs = [tab].into();
    let mut view = OverviewView::default();
    view.workspaces = [ws].into();
    view
}

/// [`with_overview`] grouped by workspace, with a detached workspace
/// `docs` (terminal 3) after `witty`: rows `witty`, 1, 2, `docs`, 3, so
/// `docs`'s card has the gap above it.
pub(super) fn with_two_cards() -> ClientApp {
    let mut app = with_overview();
    let mut view = witty_view(&app);
    let mut tab = OverviewTab::default();
    tab.id = TabId::from(11);
    tab.terminals = [overview_term(term(3), StatusView::Idle)].into();
    let mut docs = OverviewWorkspace::default();
    docs.id = WorkspaceId::from(99);
    docs.name = witty_protocol::WireName::cut("docs");
    docs.tabs = [tab].into();
    view.workspaces.try_push(docs).expect("within the cap");
    app.overview_view(view);
    if let Some(ov) = app.overview.as_mut() {
        ov.set_group(GroupBy::Workspace);
    }
    app.refresh_overview();
    for _ in 0..2 {
        app.frame(FrameIn::new(vec![]).after(0.1));
    }
    app.take_sent();
    app
}

/// A primary click at `pos`: the press in one frame, the release in the
/// next, with `after` drawn over the Overview in both.
fn click(app: &mut ClientApp, pos: Pos2, mut after: impl FnMut(&egui::Context)) {
    let button = |pressed| crate::test_events::primary(pos, pressed);
    app.frame_then(
        FrameIn::new(vec![Event::PointerMoved(pos), button(true)]).after(0.1),
        &mut after,
    );
    app.frame_then(FrameIn::new(vec![button(false)]).after(0.1), &mut after);
}

fn layout() -> frame::OverlayRects {
    frame::layout(AREA, AREA, true)
}

/// An egui popup drawn after the Overview, as its Show menu is.
fn popup(ctx: &egui::Context) {
    let id = Id::unique("test-popup");
    Popup::new(
        id,
        ctx.clone(),
        pos2(600.0, 400.0),
        LayerId::new(Order::Foreground, id),
    )
    .open_memory(None)
    .show(|ui| ui.label("Show"));
}

fn open_popup(app: &mut ClientApp) {
    Popup::open_id(&app.ctx, Id::unique("test-popup"));
    app.frame_then(FrameIn::new(vec![]).after(0.1), popup);
    assert!(Popup::is_any_open(&app.ctx), "the popup stays open");
}

#[test]
fn a_click_on_the_scrim_closes_the_overview() {
    let mut app = with_overview();
    assert!(!layout().sheet.contains(ON_SCRIM));
    click(&mut app, ON_SCRIM, |_| {});
    assert!(app.overview.is_none(), "still open");
    assert!(
        app.take_sent()
            .contains(&ClientMsg::SubscribeOverview { on: false })
    );
}

#[test]
fn a_click_on_blank_sheet_space_keeps_it_open() {
    let mut app = with_overview();
    // In the sheet's padding, beside the list.
    let sheet = layout().sheet;
    click(&mut app, pos2(sheet.left() + 6.0, sheet.center().y), |_| {});
    assert!(app.overview.is_some(), "closed");
}

#[test]
fn clear_all_sends_mark_all_seen() {
    let mut app = with_overview();
    let footer = layout().footer;
    click(
        &mut app,
        pos2(footer.left() + 20.0, footer.center().y),
        |_| {},
    );
    assert_eq!(app.take_sent(), vec![ClientMsg::MarkAllSeen]);
    assert!(app.overview.is_some());
}

#[test]
fn a_click_outside_the_sheet_closes_an_open_row_menu_first() {
    let mut app = with_overview();
    let ctrl = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };
    app.frame(FrameIn::new(vec![press_with(Key::Enter, ctrl)]).after(0.1));
    app.frame(FrameIn::new(vec![]).after(0.1));
    let menu_open = |app: &ClientApp| app.overview.as_ref().is_some_and(|ov| ov.menu().is_some());
    assert!(menu_open(&app), "the row menu opens");

    click(&mut app, ON_SCRIM, |_| {});
    assert!(app.overview.is_some(), "the click closed the Overview");
    assert!(!menu_open(&app), "the row menu stays open");
    click(&mut app, ON_SCRIM, |_| {});
    assert!(app.overview.is_none(), "the next click closes it");
}

#[test]
fn a_click_outside_the_sheet_closes_an_open_popup_first() {
    let mut app = with_overview();
    open_popup(&mut app);
    click(&mut app, ON_SCRIM, popup);
    assert!(app.overview.is_some(), "the click closed the Overview");
    assert!(!Popup::is_any_open(&app.ctx), "the popup stays open");
    click(&mut app, ON_SCRIM, popup);
    assert!(app.overview.is_none(), "the next click closes it");
}

#[test]
fn escape_closes_an_open_popup_first() {
    let mut app = with_overview();
    open_popup(&mut app);
    app.frame_then(
        FrameIn::new(vec![press_with(Key::Escape, Modifiers::NONE)]).after(0.1),
        popup,
    );
    assert!(app.overview.is_some(), "Escape closed the Overview");
    assert!(!Popup::is_any_open(&app.ctx), "the popup stays open");
    app.frame_then(
        FrameIn::new(vec![press_with(Key::Escape, Modifiers::NONE)]).after(0.1),
        popup,
    );
    assert!(app.overview.is_none(), "the next Escape closes it");
}

#[test]
fn the_gap_above_a_card_takes_no_pointer() {
    let mut app = with_two_cards();
    // The preview's seen dwell ends first, on the frames' clock, so its
    // `MarkSeen` is not among what the clicks send.
    app.frame(FrameIn::idle().after(SEEN_DWELL.as_secs_f64()));
    assert_eq!(app.take_sent(), vec![ClientMsg::MarkSeen { term: term(2) }]);
    let ov = app.overview.as_ref().expect("open");
    assert!(
        matches!(ov.rows()[3], Row::Workspace { .. }),
        "{:?}",
        ov.rows()
    );
    let list = layout().list;
    let top = list.top() + ov.row_tops()[3];
    let gap_y = top + CARD_GAP / 2.0;
    let header_y = top + CARD_GAP + 6.0;
    let (x, fold_x) = (list.center().x, list.left() + 13.0);
    let before = ov.selected_row().cloned();
    let docs = WorkspaceId::from(99);

    // A click, a click on the fold triangle's column and a double click
    // in the gap: nothing selected, folded or opened.
    click(&mut app, pos2(x, gap_y), |_| {});
    click(&mut app, pos2(fold_x, gap_y), |_| {});
    click(&mut app, pos2(x, gap_y), |_| {});
    click(&mut app, pos2(x, gap_y), |_| {});
    let ov = app.overview.as_ref().expect("still open");
    assert_eq!(ov.selected_row(), before.as_ref());
    assert!(!ov.folds().workspace(docs));
    assert_eq!(app.take_sent(), Vec::<ClientMsg>::new());

    // Just under the gap is the header.
    click(&mut app, pos2(x, header_y), |_| {});
    let ov = app.overview.as_ref().expect("still open");
    assert_eq!(ov.selected_row(), ov.rows().get(3));
}

/// The `MarkSeen`s among the messages sent since the last look.
fn marks_seen(app: &ClientApp) -> Vec<ClientMsg> {
    let mut sent = app.take_sent();
    sent.retain(|m| matches!(m, ClientMsg::MarkSeen { .. }));
    sent
}

/// The preview's seen dwell runs on the frames' clock, not the wall
/// clock: a frame just under `SEEN_DWELL` after the focused window showed
/// the preview sends nothing, the frame at it sends `MarkSeen`, however
/// long the frames took to run.
#[test]
fn the_previews_seen_dwell_follows_the_frames_time() {
    let mut app = with_overview();
    let previewed = app.overview.as_ref().and_then(|o| o.preview().term());
    assert_eq!(previewed, Some(term(2)), "the Done terminal is previewed");
    // Unfocused, no dwell runs; it starts at the next focused frame, at a
    // whole second so the dwell's end is exact.
    let t0 = app.ctx.input(|i| i.time).ceil() + 1.0;
    app.frame(FrameIn::idle().at(t0 - 0.5).focused(false));
    app.frame(FrameIn::idle().at(t0));
    assert_eq!(marks_seen(&app), vec![]);
    let dwell = SEEN_DWELL.as_secs_f64();
    app.frame(FrameIn::idle().at(t0 + dwell - 0.01));
    assert_eq!(marks_seen(&app), vec![], "under the dwell");
    app.frame(FrameIn::idle().at(t0 + dwell));
    assert_eq!(
        marks_seen(&app),
        vec![ClientMsg::MarkSeen { term: term(2) }],
        "at the dwell on the frames' clock"
    );
}

#[test]
fn single_mode_opening_a_detached_workspace_shows_it_here_and_closes() {
    use crate::overview::RowAction;
    use witty_config::WindowMode;
    use witty_protocol::AttachTo;
    let mut app = with_two_cards();
    app.settings.get_mut().workspaces.window_mode = WindowMode::Single;
    let facts = app.overview_facts();
    let ov = app.overview.as_mut().expect("open");
    let docs = WorkspaceId::from(99);
    let i = ov
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Workspace { id, .. } if *id == docs))
        .expect("docs's row");
    ov.select(i);
    ov.choose(RowAction::OpenWorkspace, facts);
    app.frame(FrameIn::new(vec![]).after(0.1));
    assert!(
        app.take_sent().contains(&ClientMsg::SwitchWorkspace {
            to: AttachTo::Workspace(docs),
            launch: None,
        }),
        "this window switches to it"
    );
    assert!(
        app.windows
            .next_launch_for_test(Some("tok".into()))
            .is_none()
    );
    assert!(
        app.overview.is_none(),
        "the Overview closes, as for this window's own workspace"
    );
}

/// Two primary clicks at `pos` whose presses are `gap` seconds apart, each
/// released 0.05 s after its press (so release to release is `gap` too).
fn clicks_apart(app: &mut ClientApp, pos: Pos2, gap: f64) {
    clicks_apart_with(app, pos, gap, |_, _| {});
}

/// [`clicks_apart`] with `between` run after the first release and before
/// the second press, given the first press's time.
fn clicks_apart_with(
    app: &mut ClientApp,
    pos: Pos2,
    gap: f64,
    between: impl FnOnce(&mut ClientApp, f64),
) {
    let button = |pressed| crate::test_events::primary(pos, pressed);
    let t0 = app.ctx.input(|i| i.time) + 1.0;
    app.frame(FrameIn::new(vec![Event::PointerMoved(pos), button(true)]).at(t0));
    app.frame(FrameIn::new(vec![button(false)]).at(t0 + 0.05));
    between(app, t0);
    app.frame(FrameIn::new(vec![button(true)]).at(t0 + gap));
    app.frame(FrameIn::new(vec![button(false)]).at(t0 + gap + 0.05));
    app.frame(FrameIn::new(vec![]).at(t0 + gap + 0.15));
}

/// A double click on a row opens it at the pace a terminal pane takes as
/// a double click (`MULTI_CLICK_SECS`), not only at egui's default 0.3 s;
/// two clicks further apart than that are two single clicks in both.
#[test]
fn a_double_click_opens_a_row_at_the_panes_pace() {
    use crate::pointer::{ClickCounter, MULTI_CLICK_SECS};
    use witty_protocol::{Pos, ScreenView};
    let reveal_3 = ClientMsg::Reveal {
        term: term(3),
        activation_token: None,
    };
    let row_center = |app: &ClientApp| {
        let ov = app.overview.as_ref().expect("open");
        assert!(
            matches!(ov.rows()[4], Row::Terminal { id, .. } if id == term(3)),
            "{:?}",
            ov.rows()
        );
        let tops = ov.row_tops();
        let list = layout().list;
        pos2(
            list.center().x,
            list.top() + f32::midpoint(tops[4], tops[5]),
        )
    };
    let pane_count = |gap: f64| {
        let mut pane = ClickCounter::default();
        let at = Pos::new(ScreenView::Primary, 0, 0);
        pane.press(0.0, at);
        pane.press(gap, at)
    };

    let inside = MULTI_CLICK_SECS - 0.05;
    assert_eq!(pane_count(inside), 2, "a pane's double click");
    let mut app = with_two_cards();
    let p = row_center(&app);
    clicks_apart(&mut app, p, inside);
    let sent = app.take_sent();
    assert!(sent.contains(&reveal_3), "not opened: {sent:?}");

    let outside = MULTI_CLICK_SECS + 0.05;
    assert_eq!(pane_count(outside), 1, "two of a pane's single clicks");
    let mut app = with_two_cards();
    let p = row_center(&app);
    clicks_apart(&mut app, p, outside);
    let sent = app.take_sent();
    assert!(!sent.contains(&reveal_3), "opened: {sent:?}");
}

/// A click on one row and, at once, a double click on the next: the
/// double click opens the second row (egui's own count would make it a
/// triple click, since it does not check where the first click was).
#[test]
fn a_double_click_right_after_a_click_on_another_row_opens() {
    let mut app = with_two_cards();
    let (a, b) = {
        let ov = app.overview.as_ref().expect("open");
        assert!(
            matches!(ov.rows()[4], Row::Terminal { id, .. } if id == term(3)),
            "{:?}",
            ov.rows()
        );
        let tops = ov.row_tops();
        let list = layout().list;
        let at = |i: usize| {
            pos2(
                list.center().x,
                list.top() + f32::midpoint(tops[i], tops[i + 1]),
            )
        };
        (at(2), at(4))
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let t0 = app.ctx.input(|i| i.time) + 1.0;
    let frames = [
        (0.0, vec![Event::PointerMoved(a), button(a, true)]),
        (0.05, vec![button(a, false)]),
        (0.15, vec![Event::PointerMoved(b), button(b, true)]),
        (0.2, vec![button(b, false)]),
        (0.3, vec![button(b, true)]),
        (0.35, vec![button(b, false)]),
        (0.45, vec![]),
    ];
    for (n, (dt, events)) in frames.into_iter().enumerate() {
        app.frame(FrameIn::new(events).at(t0 + dt));
        if n == 1 {
            let ov = app.overview.as_ref().expect("open");
            assert_eq!(
                ov.selected_row(),
                ov.rows().get(2),
                "the first click selects the other row"
            );
        }
    }
    let sent = app.take_sent();
    assert!(
        sent.contains(&ClientMsg::Reveal {
            term: term(3),
            activation_token: None,
        }),
        "not opened: {sent:?}"
    );
}

/// The view of [`with_a_pinned_row`]: `witty` (terminal 1 Idle, 2 Done)
/// and the detached `docs` with terminals 3 (`three`, if listed), 4 and 5
/// (Done).
fn pinned_view(app: &ClientApp, three: Option<StatusView>) -> OverviewView {
    let mut view = witty_view(app);
    let mut tab = OverviewTab::default();
    tab.id = TabId::from(11);
    tab.terminals = witty_protocol::WireVec::cut(
        three
            .map(|s| overview_term(term(3), s))
            .into_iter()
            .chain([4, 5].map(|n| overview_term(term(n), StatusView::Done)))
            .collect(),
    );
    let mut docs = OverviewWorkspace::default();
    docs.id = WorkspaceId::from(99);
    docs.name = witty_protocol::WireName::cut("docs");
    docs.tabs = [tab].into();
    view.workspaces.try_push(docs).expect("within the cap");
    view
}

/// [`with_overview`] grouped by workspace under Only(Done) with the view of
/// [`pinned_view`]; terminal 3 is selected and then the server clears it,
/// so it is listed only because it is selected (its pin): rows `witty`, 2,
/// `docs`, 3, 4, 5.
fn with_a_pinned_row() -> ClientApp {
    use crate::overview::StateFilter;
    let mut app = with_overview();
    let view = pinned_view(&app, Some(StatusView::Done));
    app.overview_view(view);
    if let Some(ov) = app.overview.as_mut() {
        ov.set_group(GroupBy::Workspace);
        ov.set_filter(StateFilter::Only(StatusView::Done));
    }
    app.refresh_overview();
    if let Some(ov) = app.overview.as_mut() {
        ov.select(3);
    }
    let view = pinned_view(&app, Some(StatusView::Idle));
    app.overview_view(view);
    app.refresh_overview();
    for _ in 0..2 {
        app.frame(FrameIn::new(vec![]).after(0.1));
    }
    assert_eq!(listed(&app), [term(2), term(3), term(4), term(5)]);
    assert_eq!(selected_terminal(&app), Some(term(3)));
    app.take_sent();
    app
}

/// The terminals the Overview lists, in order.
fn listed(app: &ClientApp) -> Vec<TerminalId> {
    let ov = app.overview.as_ref().expect("open");
    ov.rows()
        .iter()
        .filter_map(|r| match r {
            Row::Terminal { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

/// The selected row's terminal.
fn selected_terminal(app: &ClientApp) -> Option<TerminalId> {
    let ov = app.overview.as_ref().expect("open");
    match ov.selected_row() {
        Some(Row::Terminal { id, .. }) => Some(*id),
        _ => None,
    }
}

/// The centre of row `i` in the list.
pub(super) fn row_center(app: &ClientApp, i: usize) -> Pos2 {
    let ov = app.overview.as_ref().expect("open");
    let tops = ov.row_tops();
    let list = layout().list;
    pos2(
        list.center().x,
        list.top() + f32::midpoint(tops[i], tops[i + 1]),
    )
}

fn reveal(n: u64) -> ClientMsg {
    ClientMsg::Reveal {
        term: term(n),
        activation_token: None,
    }
}

/// A double click on terminal 4, below the pinned terminal 3: its first
/// click moves the selection off 3, which drops 3 from the list, but not
/// before the click sequence ends, so the second press lands on 4 again.
#[test]
fn a_double_click_below_a_pinned_row_opens_it() {
    use crate::pointer::MULTI_CLICK_SECS;
    let mut app = with_a_pinned_row();
    let p = row_center(&app, 4);
    let repaints = watch_repaints(&app);
    clicks_apart_with(&mut app, p, MULTI_CLICK_SECS - 0.05, |_, _| {
        // The first click's pin drop waits for the rest of the window from
        // its press (released 0.05 s after it), and asks to be drawn then.
        let waits = timed(&repaints);
        let left = MULTI_CLICK_SECS - 0.05;
        assert!(
            waits.iter().any(|d| (d.as_secs_f64() - left).abs() < 0.005),
            "no repaint {left} s on: {waits:?}"
        );
    });
    let sent = app.take_sent();
    assert!(sent.contains(&reveal(4)), "4 not opened: {sent:?}");
    assert!(!sent.contains(&reveal(5)), "5 opened: {sent:?}");
    // Once the sequence is over, the pin goes.
    let later = app.ctx.input(|i| i.time) + 1.0;
    app.frame(FrameIn::new(vec![]).at(later));
    assert_eq!(listed(&app), [term(2), term(4), term(5)]);
    assert_eq!(selected_terminal(&app), Some(term(4)));
}

/// The server drops the pinned terminal 3 between the two presses of a
/// double click on 4: the list still keeps its order till the sequence
/// ends, so 4 opens, and then 3 is gone.
#[test]
fn a_double_click_below_a_pinned_row_opens_it_when_the_server_drops_the_pin_between() {
    use crate::pointer::MULTI_CLICK_SECS;
    let mut app = with_a_pinned_row();
    let p = row_center(&app, 4);
    clicks_apart_with(&mut app, p, MULTI_CLICK_SECS - 0.05, |app, t0| {
        let view = pinned_view(app, None);
        app.overview_view(view);
        // As `logic` runs it, then a frame of its own.
        app.refresh_overview();
        app.frame(FrameIn::new(vec![]).at(t0 + 0.15));
    });
    let sent = app.take_sent();
    assert!(sent.contains(&reveal(4)), "4 not opened: {sent:?}");
    assert!(!sent.contains(&reveal(5)), "5 opened: {sent:?}");
    let later = app.ctx.input(|i| i.time) + 1.0;
    app.frame(FrameIn::new(vec![]).at(later));
    assert_eq!(listed(&app), [term(2), term(4), term(5)]);
    assert_eq!(selected_terminal(&app), Some(term(4)));
}

/// Records every repaint request egui gets from now on, with its delay.
fn watch_repaints(app: &ClientApp) -> Arc<Mutex<Vec<Duration>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    app.ctx.set_repaint_observer(move |info| {
        sink.lock().expect("not poisoned").push(info.delay);
    });
    seen
}

/// The timed repaints (neither at once nor never) asked for so far, taken.
fn timed(repaints: &Mutex<Vec<Duration>>) -> Vec<Duration> {
    std::mem::take(&mut *repaints.lock().expect("not poisoned"))
        .into_iter()
        .filter(|d| !d.is_zero() && *d < Duration::MAX)
        .collect()
}

/// One pass of a minimized window as eframe runs it: only `logic`, through
/// egui's `run_logic`, which takes the window list but leaves the clock
/// where the last drawn pass left it; the Overview's part of `logic`.
fn minimized_pass(app: &mut ClientApp) {
    let mut input = egui::RawInput::default();
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .minimized = Some(true);
    let ctx = app.ctx.clone();
    let _ = ctx.run_logic(&input, |_| app.refresh_overview());
}

/// A window minimized within the double click window of a click whose pin
/// drop waits: its clock stands still (eframe runs only `logic`), so the
/// hold ends at once and the pin goes, rather than asking for a repaint
/// after the window over and over while nothing is drawn.
#[test]
fn a_hidden_window_ends_the_click_hold_below_a_pinned_row() {
    let mut app = with_a_pinned_row();
    let p = row_center(&app, 4);
    click(&mut app, p, |_| {});
    assert_eq!(listed(&app), [term(2), term(3), term(4), term(5)], "held");
    let repaints = watch_repaints(&app);
    minimized_pass(&mut app);
    assert_eq!(listed(&app), [term(2), term(4), term(5)], "the hold ended");
    assert_eq!(timed(&repaints), [], "a timed repaint while hidden");
    minimized_pass(&mut app);
    assert_eq!(
        std::mem::take(&mut *repaints.lock().expect("not poisoned")),
        [],
        "the hidden window keeps waking"
    );
}

/// A second click on terminal 4's place after the double click window:
/// the pin went when the window passed, so it is a single click on the
/// row now there (5), and nothing opens.
#[test]
fn a_slow_second_click_below_a_pinned_row_is_a_single_click() {
    use crate::pointer::MULTI_CLICK_SECS;
    let mut app = with_a_pinned_row();
    let p = row_center(&app, 4);
    clicks_apart(&mut app, p, MULTI_CLICK_SECS + 0.05);
    let sent = app.take_sent();
    assert!(!sent.contains(&reveal(4)), "4 opened: {sent:?}");
    assert!(!sent.contains(&reveal(5)), "5 opened: {sent:?}");
    assert_eq!(listed(&app), [term(2), term(4), term(5)]);
    assert_eq!(selected_terminal(&app), Some(term(5)));
}

/// A key that moves the selection between the two clicks rebuilds the list
/// at once (the pin goes with the key), so the second press is a single
/// click on the row now under the pointer (5), and nothing opens.
#[test]
fn a_key_between_two_clicks_below_a_pinned_row_rebuilds_at_once() {
    use crate::pointer::MULTI_CLICK_SECS;
    let mut app = with_a_pinned_row();
    let p = row_center(&app, 4);
    clicks_apart_with(&mut app, p, MULTI_CLICK_SECS - 0.05, |app, t0| {
        app.frame(FrameIn::new(vec![press_with(Key::ArrowDown, Modifiers::NONE)]).at(t0 + 0.15));
        assert_eq!(selected_terminal(app), Some(term(5)));
        assert_eq!(
            listed(app),
            [term(2), term(4), term(5)],
            "the key's rebuild waits for nothing"
        );
    });
    let sent = app.take_sent();
    assert!(!sent.contains(&reveal(4)), "4 opened: {sent:?}");
    assert!(!sent.contains(&reveal(5)), "5 opened: {sent:?}");
    assert_eq!(selected_terminal(&app), Some(term(5)));
}

/// A click on a row, one on blank sheet space, then one on the row again,
/// all within `MULTI_CLICK_SECS`: no double click (a press elsewhere ends
/// the row's count, as it does in a pane).
#[test]
fn a_click_elsewhere_between_two_clicks_on_a_row_is_no_double_click() {
    let mut app = with_two_cards();
    let row = {
        let ov = app.overview.as_ref().expect("open");
        let tops = ov.row_tops();
        let list = layout().list;
        pos2(
            list.center().x,
            list.top() + f32::midpoint(tops[4], tops[5]),
        )
    };
    let sheet = layout().sheet;
    let blank = pos2(sheet.left() + 6.0, sheet.center().y);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let t0 = app.ctx.input(|i| i.time) + 1.0;
    for (dt, events) in [
        (0.0, vec![Event::PointerMoved(row), button(row, true)]),
        (0.05, vec![button(row, false)]),
        (0.1, vec![Event::PointerMoved(blank), button(blank, true)]),
        (0.15, vec![button(blank, false)]),
        (0.2, vec![Event::PointerMoved(row), button(row, true)]),
        (0.25, vec![button(row, false)]),
        (0.35, vec![]),
    ] {
        app.frame(FrameIn::new(events).at(t0 + dt));
    }
    let sent = app.take_sent();
    assert!(
        !sent.contains(&ClientMsg::Reveal {
            term: term(3),
            activation_token: None,
        }),
        "opened: {sent:?}"
    );
}

/// A click on a row, one on a status heading (a row that does nothing),
/// then one on the row again, all within `MULTI_CLICK_SECS`: no double
/// click (the heading ends the row's count, as a press off the rows does).
#[test]
fn a_click_on_a_heading_between_two_clicks_on_a_row_is_no_double_click() {
    let mut app = with_overview();
    let mut view = witty_view(&app);
    let mut tab = OverviewTab::default();
    tab.id = TabId::from(11);
    tab.terminals = [overview_term(term(3), StatusView::Done)].into();
    let mut docs = OverviewWorkspace::default();
    docs.id = WorkspaceId::from(99);
    docs.name = witty_protocol::WireName::cut("docs");
    docs.tabs = [tab].into();
    view.workspaces.try_push(docs).expect("within the cap");
    app.overview_view(view);
    app.refresh_overview();
    for _ in 0..2 {
        app.frame(FrameIn::new(vec![]).after(0.1));
    }
    app.take_sent();
    let (row, heading) = {
        let ov = app.overview.as_ref().expect("open");
        let rows = ov.rows();
        let find = |p: &dyn Fn(&Row) -> bool| {
            rows.iter()
                .position(p)
                .unwrap_or_else(|| panic!("{rows:?}"))
        };
        let x = find(&|r| matches!(r, Row::Terminal { id, .. } if *id == term(3)));
        let h = find(&|r| matches!(r, Row::StatusHeader { .. }));
        let tops = ov.row_tops();
        let list = layout().list;
        let at = |i: usize| {
            pos2(
                list.center().x,
                list.top() + f32::midpoint(tops[i], tops[i + 1]),
            )
        };
        (at(x), at(h))
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let t0 = app.ctx.input(|i| i.time) + 1.0;
    for (dt, events) in [
        (0.0, vec![Event::PointerMoved(row), button(row, true)]),
        (0.05, vec![button(row, false)]),
        (
            0.1,
            vec![Event::PointerMoved(heading), button(heading, true)],
        ),
        (0.15, vec![button(heading, false)]),
        (0.2, vec![Event::PointerMoved(row), button(row, true)]),
        (0.25, vec![button(row, false)]),
        (0.35, vec![]),
    ] {
        app.frame(FrameIn::new(events).at(t0 + dt));
    }
    let sent = app.take_sent();
    assert!(
        !sent.contains(&ClientMsg::Reveal {
            term: term(3),
            activation_token: None,
        }),
        "opened: {sent:?}"
    );
}

/// Resize mode set as the notice test sets it.
fn in_resize_mode() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    let tab = app.active_tab_id().expect("a tab");
    app.enter_mode(crate::key_mode::KeyMode::Resize(tab));
    assert!(app.mode.resize().is_some());
    app
}

#[test]
fn resize_mode_ends_when_the_overview_opens() {
    // By the command (Workspace menu, palette).
    let mut app = in_resize_mode();
    app.run(crate::command::Command::OpenOverview);
    assert!(app.overview.is_some());
    app.frame(Vec::new());
    assert!(app.mode.resize().is_none(), "after the command");
    app.close_overview();
    app.frame(Vec::new());
    assert!(app.mode.resize().is_none(), "after the Overview closes");

    // By `open_overview` itself (the tray's path).
    let mut app = in_resize_mode();
    app.open_overview(OverviewRequest::Show);
    app.frame(Vec::new());
    assert!(app.mode.resize().is_none(), "after open_overview");
    app.close_overview();
    app.frame(Vec::new());
    assert!(app.mode.resize().is_none(), "after the Overview closes");
}

#[test]
fn the_overview_opens_with_the_remembered_grouping_and_folds() {
    let mut app = ClientApp::for_test();
    app.client_state.overview = witty_core::OverviewLayout {
        group: witty_core::OverviewGrouping::Workspace,
        quiet_folded: false,
        closed_folded: true,
    };
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.open_overview(OverviewRequest::Show);
    let ov = app.overview.as_ref().expect("open");
    assert_eq!(ov.list_options().group, GroupBy::Workspace);
    assert_eq!(ov.layout(), app.client_state.overview);
}

#[test]
fn a_grouping_or_fold_change_is_remembered_but_not_the_filter_or_search() {
    let mut app = with_overview();
    if let Some(ov) = app.overview.as_mut() {
        ov.set_group(GroupBy::Workspace);
        ov.toggle_closed();
    }
    app.frame(FrameIn::new(vec![]).after(0.1));
    let remembered = app.client_state.overview;
    assert_eq!(remembered.group, witty_core::OverviewGrouping::Workspace);
    assert!(remembered.closed_folded);
    assert!(remembered.quiet_folded, "untouched");
    // Show and the search stay with this window.
    if let Some(ov) = app.overview.as_mut() {
        ov.set_filter(crate::overview::StateFilter::Only(StatusView::Failed));
    }
    app.frame(FrameIn::new(vec![]).after(0.1));
    assert_eq!(app.client_state.overview, remembered);
    // A window opened next (a fresh app with this state) starts unfiltered.
    let mut next = ClientApp::for_test();
    next.client_state = app.client_state;
    next.show(split(SplitDir::Right, term(1), term(2)));
    next.open_overview(OverviewRequest::Show);
    let opts = next.overview.as_ref().expect("open").list_options();
    assert_eq!(opts.group, GroupBy::Workspace);
    assert_eq!(opts.filter, crate::overview::StateFilter::All);
    assert_eq!(opts.query, "");
}

/// `with_two_cards` with terminal 3 (another window's) previewed, the keyboard in the preview, its streamed screen
/// having bracketed paste `bracketed`, and a paste of `text` asked for and answered.
pub(super) fn paste_into_the_preview(bracketed: bool, text: &str) -> ClientApp {
    let mut app = with_two_cards();
    let ov = app.overview.as_mut().expect("open");
    let row = ov
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id, .. } if *id == term(3)))
        .expect("terminal 3's row");
    ov.select(row);
    move_keyboard(&mut app, KeyboardAt::Preview);
    let ov = app.overview.as_mut().expect("open");
    let mut u = update(3, 1);
    u.modes.bracketed_paste = bracketed;
    ov.apply_preview(&u);
    app.take_sent();
    app.frame(
        FrameIn::new(vec![press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT)]).after(0.1),
    );
    app.frame(FrameIn::new(vec![Event::Paste(text.to_owned())]).after(0.1));
    app
}

#[test]
fn overview_preview_multi_line_paste_asks_when_unbracketed() {
    let app = paste_into_the_preview(false, "a\nb");
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Paste { .. })),
        "sent before asking"
    );
    assert!(
        matches!(app.dialog.as_ref(), Some(super::Dialog::Paste { term: t, .. }) if *t == term(3)),
        "no paste dialog"
    );
}

#[test]
fn overview_preview_paste_checks_again_on_confirm() {
    use super::paste_tests::{LARGE_LINES_UNBRACKETED, click_button, large_lines};
    let text = large_lines();
    let mut app = paste_into_the_preview(true, &text);
    let question = |app: &ClientApp| match app.dialog.as_ref() {
        Some(super::Dialog::Paste { question, .. }) => Some(question.clone()),
        _ => None,
    };
    assert_eq!(question(&app).as_deref(), Some("Paste this text?\n80 KiB."));
    // The previewed terminal's program turns bracketed paste off.
    let mut off = update(3, 2);
    off.modes.bracketed_paste = false;
    if let Some(ov) = app.overview.as_mut() {
        ov.apply_preview(&off);
    }
    click_button(&mut app, "Paste");
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Paste { .. })),
        "sent with a reason not shown"
    );
    assert_eq!(question(&app).as_deref(), Some(LARGE_LINES_UNBRACKETED));
    click_button(&mut app, "Paste");
    assert!(!app.dialog.is_open());
    assert!(
        app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Paste { term: t, .. } if *t == term(3))),
        "sent on the second Paste"
    );
}

#[test]
fn overview_preview_paste_sends_when_bracketed() {
    let app = paste_into_the_preview(true, "a\nb");
    assert!(!app.dialog.is_open());
    let sent = app.take_sent();
    assert!(
        sent.iter()
            .any(|m| matches!(m, ClientMsg::Paste { term: t, text }
            if *t == term(3) && text.as_str() == "a\nb")),
        "{sent:?}"
    );
}

/// A window whose Overview previews terminal 9, which is listed in another
/// workspace. `in_workspace`: a pane of this window shows 9 too. `own`: the
/// window holds a screen for 9. `streamed`: an update streamed for 9 reached
/// the preview (4 columns wide, unlike the window's 80); the preview keeps it
/// only while it streams 9.
pub(super) fn previewing_nine(in_workspace: bool, own: bool, streamed: bool) -> ClientApp {
    let mut app = ClientApp::for_test();
    let other = if in_workspace { term(9) } else { term(2) };
    app.show(split(SplitDir::Right, term(1), other));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    if own {
        app.add_term(term(9), term_view(80, 24, 0, 0));
    }
    app.open_overview(OverviewRequest::Show);
    let mut view = witty_view(&app);
    view.workspaces
        .try_push(other_workspace())
        .expect("within the cap");
    app.overview_view(view);
    app.refresh_overview();
    select_term(&mut app, term(9));
    if streamed {
        app.overview
            .as_mut()
            .expect("open")
            .apply_preview(&update(9, 1));
    }
    app
}

/// Whether a frame paints the preview's grid (a callback inside the grid
/// rect the frame lays out), and the columns of the grid the window
/// prepares for that rect (`None`: it prepares nothing).
fn painted_and_prepared(app: &mut ClientApp) -> (bool, Option<u16>) {
    // The first pass lays the overlay out and knows its widgets.
    app.frame(FrameIn::new(vec![]).after(0.1));
    let out = app.frame(FrameIn::new(vec![]).after(0.1));
    let (_, grid) = app.overview_layout(AREA, AREA).expect("open");
    let callbacks = callback_rects(&out);
    assert!(
        callbacks.iter().all(|r| grid.expand(1.0).contains_rect(*r)),
        "{callbacks:?} outside the preview's grid {grid:?}"
    );
    let prepared = app.preview_grid(grid).map(|g| g.cols());
    (!callbacks.is_empty(), prepared)
}

#[test]
fn a_painted_preview_was_prepared_from_the_same_screen() {
    // Eight combinations: the window's screen only shows for a terminal in
    // its workspace, which is never streamed (an update streamed for it is
    // dropped); the streamed one shows for any other.
    for in_workspace in [false, true] {
        for own in [false, true] {
            for streamed in [false, true] {
                let mut app = previewing_nine(in_workspace, own, streamed);
                let (painted, prepared) = painted_and_prepared(&mut app);
                let case = format!("in workspace {in_workspace}, own {own}, streamed {streamed}");
                let cols = if in_workspace && own {
                    // The window's 80 columns, cut to what fits.
                    Some(
                        app.preview_fit(app.overview_layout(AREA, AREA).expect("open").1)
                            .0
                            .min(80),
                    )
                } else if streamed && !in_workspace {
                    Some(4)
                } else {
                    None
                };
                assert_eq!(painted, cols.is_some(), "painted: {case}");
                assert_eq!(prepared, cols, "prepared: {case}");
                // Twice in one frame (an atlas eviction prepares again).
                let (_, grid) = app.overview_layout(AREA, AREA).expect("open");
                let once = app.preview_grid(grid).map(|g| format!("{g:?}"));
                let again = app.preview_grid(grid).map(|g| format!("{g:?}"));
                assert_eq!(again, once, "prepared twice: {case}");
            }
        }
    }
}

#[test]
fn nothing_previewed_paints_and_prepares_nothing() {
    let mut app = with_overview();
    // A search nothing matches: no row selected, nothing previewed.
    app.overview.as_mut().expect("open").set_query("zzz");
    assert_eq!(painted_and_prepared(&mut app), (false, None));
}

/// The Overview with the keyboard in its search box, after a frame with
/// the Paste chord: eframe answers it two drawn frames later.
fn box_paste_asked() -> ClientApp {
    let mut app = with_overview();
    app.frame(FrameIn::new(vec![press_with(Key::F, Modifiers::CTRL)]).after(0.1));
    app.frame(
        FrameIn::new(vec![press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT)]).after(0.1),
    );
    app
}

#[test]
fn a_box_paste_arrives_two_frames_after_it_was_asked() {
    // eframe reads the clipboard while painting the frame after the one
    // that asked, and gives its text to the frame after that.
    let mut app = box_paste_asked();
    app.frame(FrameIn::new(vec![]).after(0.1));
    app.frame(FrameIn::new(vec![Event::Paste("zz".into())]).after(0.1));
    let ov = app.overview.as_ref().expect("open");
    assert_eq!(ov.list_options().query, "zz");
}

#[test]
fn a_frame_of_two_passes_ages_a_box_paste_pin_once() {
    // egui runs a second pass when one asks to discard the first: still one
    // frame for the clipboard's answer.
    let mut app = box_paste_asked();
    let mut passes = 0;
    app.frame_then(FrameIn::new(vec![]).after(0.1), |ctx| {
        passes += 1;
        if ctx.current_pass_index() == 0 {
            ctx.request_discard("a test's second pass");
        }
    });
    assert_eq!(passes, 2, "egui ran the second pass");
    app.frame(FrameIn::new(vec![Event::Paste("zz".into())]).after(0.1));
    let ov = app.overview.as_ref().expect("open");
    assert_eq!(ov.list_options().query, "zz");
}

#[test]
fn a_hidden_frame_does_not_age_a_box_paste_pin() {
    // A hidden window runs only `logic`: eframe reads no clipboard then,
    // and the pin waits with it.
    let mut app = box_paste_asked();
    app.frame(FrameIn::new(vec![]).hidden().after(0.1));
    app.frame(FrameIn::new(vec![]).after(0.1));
    app.frame(FrameIn::new(vec![]).hidden().after(0.1));
    app.frame(FrameIn::new(vec![Event::Paste("zz".into())]).after(0.1));
    let ov = app.overview.as_ref().expect("open");
    assert_eq!(ov.list_options().query, "zz");
}

#[test]
fn a_box_paste_pin_ends_after_the_frame_its_answer_can_arrive_in() {
    // An empty clipboard: no answer. A paste after that is nobody's.
    let mut app = box_paste_asked();
    for _ in 0..2 {
        app.frame(FrameIn::new(vec![]).after(0.1));
    }
    app.frame(FrameIn::new(vec![Event::Paste("zz".into())]).after(0.1));
    let ov = app.overview.as_ref().expect("open");
    assert_eq!(ov.list_options().query, "");
}

#[test]
fn a_box_paste_pin_ends_while_a_dialog_has_the_keys() {
    // The frames that could carry the answer go to a dialog, whose own
    // text field takes it. A later paste in the box is nobody's.
    let mut app = box_paste_asked();
    assert!(app.open_dialog(super::Dialog::About));
    for _ in 0..2 {
        app.frame(FrameIn::new(vec![]).after(0.1));
    }
    app.close_dialog();
    app.frame(FrameIn::new(vec![Event::Paste("zz".into())]).after(0.1));
    let ov = app.overview.as_ref().expect("open");
    assert_eq!(ov.list_options().query, "");
}

/// The terminal the Overview streams as the preview.
fn streamed(app: &ClientApp) -> Option<TerminalId> {
    app.overview.as_ref().expect("open").streamed()
}

#[test]
fn a_terminal_listed_here_that_no_pane_shows_is_streamed() {
    // The view lists terminal 9 in this window's workspace, but the
    // window's layout without it arrived first: the window has no screen
    // for 9, so the preview streams it.
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    app.open_overview(OverviewRequest::Show);
    let mut tab = OverviewTab::default();
    tab.id = TabId::from(10);
    tab.terminals = [
        overview_term(term(1), StatusView::Idle),
        overview_term(term(2), StatusView::Idle),
        overview_term(term(9), StatusView::Idle),
    ]
    .into();
    let mut ws = OverviewWorkspace::default();
    ws.id = app.mirror.workspace().expect("a workspace").id;
    ws.name = witty_protocol::WireName::cut("witty");
    ws.window = Some(WindowId::from(1));
    ws.tabs = [tab].into();
    let mut view = OverviewView::default();
    view.workspaces = [ws].into();
    app.overview_view(view);
    app.refresh_overview();
    select_term(&mut app, term(9));
    assert_eq!(streamed(&app), Some(term(9)));
    app.overview
        .as_mut()
        .expect("open")
        .apply_preview(&update(9, 1));
    assert_eq!(painted_and_prepared(&mut app), (true, Some(4)));
}

#[test]
fn a_terminal_listed_elsewhere_that_a_pane_shows_is_not_streamed() {
    // The view lists terminal 9 in another window's workspace, but this
    // window's layout already shows it: the window's copy is the screen.
    let app = previewing_nine(true, true, false);
    assert_eq!(streamed(&app), None);
}

#[test]
fn a_streamed_terminal_a_pane_comes_to_show_stops_streaming() {
    // Terminal 9 joins this window's layout before the view says so: its
    // streamed screen becomes the window's copy, and the stream stops.
    let mut app = previewing_nine(false, false, true);
    assert_eq!(streamed(&app), Some(term(9)));
    app.show(split(SplitDir::Right, term(1), term(9)));
    app.refresh_overview();
    assert_eq!(streamed(&app), None);
    assert_eq!(app.mirror.term(term(9)).map(|v| v.grid.cols()), Some(4));
    assert_eq!(painted_and_prepared(&mut app).1, Some(4));
}

/// What the window itself asked egui to repaint for a primary click at
/// `pos` (the press in one frame, the release in the next), by call site;
/// egui's own requests, for the input, are left out. The window is
/// unfocused, so the preview's dwell asks for none.
fn repaints_for_click(app: &mut ClientApp, pos: Pos2) -> Vec<egui::RepaintCause> {
    let crate_dir = file!().split("/src/").next().expect("a path");
    let button = |pressed| crate::test_events::primary(pos, pressed);
    let mut asked = Vec::new();
    for (n, events) in [
        vec![Event::PointerMoved(pos), button(true)],
        vec![button(false)],
        vec![],
    ]
    .into_iter()
    .enumerate()
    {
        app.frame(FrameIn::new(events).after(0.1).focused(false));
        // egui hands out a pass's causes once the next has begun.
        if n > 0 {
            asked.extend(app.ctx.repaint_causes());
        }
    }
    asked.retain(|c| c.file.starts_with(crate_dir));
    asked
}

#[test]
fn a_click_in_the_toolbar_asks_for_a_repaint() {
    // A click in the search box moves the keyboard there, and nothing else:
    // without a repaint it would show only on the next input.
    let mut app = with_overview();
    let bar = layout().toolbar;
    let asked = repaints_for_click(&mut app, pos2(bar.left() + 40.0, bar.center().y));
    assert!(!asked.is_empty(), "no repaint asked for");
    app.frame(FrameIn::new(vec![Event::Text("q".into())]).after(0.1));
    let ov = app.overview.as_ref().expect("open");
    assert_eq!(ov.list_options().query, "q", "the click missed the box");

    // A click on blank sheet space changes nothing and asks for nothing.
    let mut app = with_overview();
    let sheet = layout().sheet;
    let blank = pos2(sheet.left() + 6.0, sheet.center().y);
    let asked = repaints_for_click(&mut app, blank);
    assert!(asked.is_empty(), "{asked:?}");

    // A click on Quiet's heading folds it, and asks for one.
    let mut app = with_overview();
    let ov = app.overview.as_ref().expect("open");
    let folded = ov.layout().quiet_folded;
    let quiet = ov
        .rows()
        .iter()
        .position(|r| matches!(r, Row::QuietHeader { .. }))
        .unwrap_or_else(|| panic!("{:?}", ov.rows()));
    let p = row_center(&app, quiet);
    let asked = repaints_for_click(&mut app, p);
    assert!(!asked.is_empty(), "no repaint asked for");
    let ov = app.overview.as_ref().expect("open");
    assert_ne!(
        ov.layout().quiet_folded,
        folded,
        "the click missed the fold"
    );
}

/// `[workspaces] window_mode` reloaded to `mode` and drawn over an open Overview.
fn reload_window_mode(app: &mut ClientApp, mode: witty_config::WindowMode) {
    let mut new = app.settings.get().clone();
    new.workspaces.window_mode = mode;
    app.reload_file(new);
    app.frame(FrameIn::new(vec![]).after(0.1));
    assert_eq!(app.settings.get().workspaces.window_mode, mode, "applied");
}

/// The Overview with terminal 1 selected (it shares its workspace, so Move to New Window is offered in Window mode).
fn with_terminal_1_selected() -> ClientApp {
    let mut app = with_two_cards();
    let ov = app.overview.as_mut().expect("open");
    let row = ov
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id, .. } if *id == term(1)))
        .expect("terminal 1's row");
    ov.select(row);
    app
}

/// The row menu's entries, or none when it is closed.
fn menu_entries(app: &ClientApp) -> Vec<crate::overview::RowAction> {
    app.overview
        .as_ref()
        .and_then(|ov| ov.menu())
        .map_or_else(Vec::new, |m| m.actions().to_vec())
}

/// Opens the row menu from the keyboard (Ctrl+Enter) and closes it with Escape.
fn open_row_menu(app: &mut ClientApp) {
    let ctrl = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };
    app.frame(FrameIn::new(vec![press_with(Key::Enter, ctrl)]).after(0.1));
}

#[test]
fn the_row_menu_s_rows_have_no_border() {
    // Borders go around controls, not a menu's rows.
    let mut app = with_terminal_1_selected();
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    open_row_menu(&mut app);
    let mut out = app.frame(FrameIn::new(vec![]).after(0.1));
    for _ in 0..5 {
        out = app.frame(FrameIn::new(vec![]).after(0.1));
    }
    let menu = app
        .ctx
        .memory(|m| m.area_rect(Id::unique("witty-overview-row-menu")))
        .expect("the row menu is open");
    let rows: Vec<_> = super::test_support::shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) if menu.contains_rect(r.rect) && r.fill.a() > 0 => Some(r),
            _ => None,
        })
        .collect();
    let highlight = app.ctx.global_style().visuals.selection.bg_fill;
    assert!(
        rows.iter().any(|r| r.fill == highlight),
        "the highlighted row is drawn: {rows:?}"
    );
    assert!(rows.iter().all(|r| r.stroke.is_empty()), "{rows:?}");
}

#[test]
fn a_window_mode_change_reaches_an_open_overview() {
    use crate::overview::RowAction::MoveToNewWindow;
    use witty_config::WindowMode::{Single, Window};
    let moves_out = ClientMsg::MoveTerminalToNewWindow { term: term(1) };
    let shift_enter = || FrameIn::new(vec![press_with(Key::Enter, Modifiers::SHIFT)]).after(0.1);
    let escape = || FrameIn::new(vec![press_with(Key::Escape, Modifiers::NONE)]).after(0.1);

    // Window mode to single window mode, Overview open throughout: the next menu offers no Move to New Window and
    // Shift+Enter, in the frame right after the change, does nothing.
    let mut app = with_terminal_1_selected();
    open_row_menu(&mut app);
    assert!(
        menu_entries(&app).contains(&MoveToNewWindow),
        "Window mode offers it"
    );
    app.frame(escape());
    reload_window_mode(&mut app, Single);
    open_row_menu(&mut app);
    let entries = menu_entries(&app);
    assert!(
        !entries.is_empty() && !entries.contains(&MoveToNewWindow),
        "{entries:?}"
    );
    app.frame(escape());
    app.take_sent();
    app.frame(shift_enter());
    assert!(
        !app.take_sent().contains(&moves_out),
        "Shift+Enter does nothing in single window mode"
    );

    // And back: both reach the open Overview.
    reload_window_mode(&mut app, Window);
    open_row_menu(&mut app);
    assert!(
        menu_entries(&app).contains(&MoveToNewWindow),
        "back in Window mode"
    );
    app.frame(escape());
    app.take_sent();
    app.frame(shift_enter());
    assert!(
        app.take_sent().contains(&moves_out),
        "Shift+Enter moves the terminal out again"
    );

    // Shift+Enter in the same frame as the change's arrival.
    let mut app = with_terminal_1_selected();
    let mut new = app.settings.get().clone();
    new.workspaces.window_mode = Single;
    app.reload_file(new);
    app.frame(shift_enter());
    assert!(
        !app.take_sent().contains(&moves_out),
        "the reload applies before the key"
    );

    // A row menu open across the change still runs its entry.
    let mut app = with_terminal_1_selected();
    open_row_menu(&mut app);
    let at = menu_entries(&app)
        .iter()
        .position(|a| *a == MoveToNewWindow)
        .expect("offered");
    reload_window_mode(&mut app, Single);
    assert!(
        app.overview.as_ref().is_some_and(|ov| ov.menu().is_some()),
        "still open"
    );
    app.take_sent();
    let down = || FrameIn::new(vec![press_with(Key::ArrowDown, Modifiers::NONE)]).after(0.1);
    for _ in 0..at {
        app.frame(down());
    }
    app.frame(FrameIn::new(vec![press_with(Key::Enter, Modifiers::NONE)]).after(0.1));
    assert!(
        app.take_sent().contains(&moves_out),
        "the entry the menu offered runs"
    );
}

/// The view of [`with_forty_workspaces`].
fn forty_workspaces(app: &ClientApp) -> OverviewView {
    let mut view = witty_view(app);
    for ws in &mut view.workspaces {
        for tab in &mut ws.tabs {
            for t in &mut tab.terminals {
                if t.view.id == term(1) {
                    t.title = witty_protocol::WireName::cut("target");
                }
            }
        }
    }
    for n in 1..40_u64 {
        let mut tab = OverviewTab::default();
        tab.id = TabId::from(100 + n);
        tab.terminals = [overview_term(term(100 + n), StatusView::Idle)].into();
        let mut ws = OverviewWorkspace::default();
        ws.id = WorkspaceId::from(100 + n);
        ws.name = witty_protocol::WireName::cut(format!("workspace {n}"));
        ws.tabs = [tab].into();
        view.workspaces.try_push(ws).expect("within the cap");
    }
    view
}

/// [`with_overview`] grouped by workspace with forty workspaces (`witty`
/// and 39 detached, one terminal each), so the first terminal's row menu
/// has an entry for each of the others and the list is far longer than
/// the window.
fn with_forty_workspaces() -> ClientApp {
    let mut app = with_overview();
    let view = forty_workspaces(&app);
    app.overview_view(view);
    if let Some(ov) = app.overview.as_mut() {
        ov.set_group(GroupBy::Workspace);
    }
    app.refresh_overview();
    if let Some(ov) = app.overview.as_mut() {
        let row = ov
            .rows()
            .iter()
            .position(|r| matches!(r, Row::Terminal { id, .. } if *id == term(1)))
            .expect("terminal 1's row");
        ov.select(row);
    }
    for _ in 0..2 {
        app.frame(FrameIn::new(vec![]).after(0.1));
    }
    app.take_sent();
    app
}

fn key_frame(key: Key) -> FrameIn {
    FrameIn::new(vec![press_with(key, Modifiers::NONE)]).after(0.1)
}

/// The labels of the open row menu.
fn menu_labels(app: &ClientApp) -> Vec<String> {
    app.overview
        .as_ref()
        .and_then(|ov| ov.menu())
        .map_or_else(Vec::new, |m| m.labels().to_vec())
}

/// The entries of the open row menu that are drawn, with their rects.
fn drawn_entries(app: &ClientApp, out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
    use super::test_support::shapes;
    let labels = menu_labels(app);
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if labels.iter().any(|l| l == t.galley.text()) => Some((
                t.galley.text().to_owned(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn a_long_row_menu_stays_inside_the_window() {
    let mut app = with_forty_workspaces();
    app.frame(key_frame(Key::Menu));
    let out = app.frame(FrameIn::new(vec![]).after(0.1));
    let labels = menu_labels(&app);
    assert!(labels.len() >= 40, "{} entries", labels.len());
    let inside = |app: &ClientApp, out: &egui::FullOutput, label: &str| {
        let entries = drawn_entries(app, out);
        let (_, r) = entries
            .iter()
            .find(|(l, _)| l == label)
            .unwrap_or_else(|| panic!("{label:?} is drawn"));
        AREA.contains_rect(*r)
    };
    assert!(inside(&app, &out, &labels[0]), "the first entry shows");

    // Walk the highlight to the last entry: it scrolls into view.
    for _ in 1..labels.len() {
        app.frame(key_frame(Key::ArrowDown));
    }
    let out = app.frame(FrameIn::new(vec![]).after(0.1));
    let last = labels.last().expect("entries");
    assert!(inside(&app, &out, last), "the last entry is in the window");
    let drawn = drawn_entries(&app, &out);
    assert!(
        drawn.iter().all(|(_, r)| AREA.contains_rect(*r)),
        "no drawn entry is outside the window: {drawn:?}"
    );

    // Enter on the last entry runs it.
    app.take_sent();
    app.frame(key_frame(Key::Enter));
    assert!(!app.take_sent().is_empty(), "the last entry ran");
    assert!(app.overview.as_ref().is_some_and(|ov| ov.menu().is_none()));

    // A right click near the window's bottom edge (a short window): the
    // menu stays inside it.
    let mut app = with_forty_workspaces();
    let short = egui::Rect::from_min_max(AREA.min, pos2(AREA.right(), 250.0));
    let idle = || FrameIn::new(vec![]).after(0.1).screen(short);
    let target = target_row(&app.frame(idle())).expect("the selected row is drawn");
    let near_bottom = target.center();
    assert!(near_bottom.y > short.bottom() - 150.0, "{near_bottom:?}");
    let button = |pressed| {
        crate::test_events::button(
            near_bottom,
            PointerButton::Secondary,
            pressed,
            Modifiers::NONE,
        )
    };
    app.frame(
        FrameIn::new(vec![Event::PointerMoved(near_bottom)])
            .after(0.1)
            .screen(short),
    );
    app.frame(FrameIn::new(vec![button(true)]).after(0.1).screen(short));
    app.frame(FrameIn::new(vec![button(false)]).after(0.1).screen(short));
    app.frame(idle());
    let out = app.frame(idle());
    assert!(
        app.overview.as_ref().is_some_and(|ov| ov.menu().is_some()),
        "the right click opened the menu"
    );
    let drawn = drawn_entries(&app, &out);
    assert!(!drawn.is_empty(), "the menu is drawn");
    assert!(
        drawn.iter().all(|(_, r)| short.contains_rect(*r)),
        "a menu asked for near the bottom edge stays inside: {drawn:?}"
    );
}

/// The entries drawn of the row menu opened with the Menu key in a window of
/// `height`, and whether the selected row is drawn there.
fn menu_in_short_window(height: f32) -> (egui::Rect, Vec<(String, egui::Rect)>, bool, f32) {
    let mut app = with_forty_workspaces();
    let short = egui::Rect::from_min_max(AREA.min, pos2(AREA.right(), height));
    let idle = || FrameIn::new(vec![]).after(0.1).screen(short);
    app.frame(idle());
    app.frame(
        FrameIn::new(vec![press_with(Key::Menu, Modifiers::NONE)])
            .after(0.1)
            .screen(short),
    );
    app.frame(idle());
    let out = app.frame(idle());
    let row = target_row(&out).is_some();
    let entries = drawn_entries(&app, &out);
    // The menu's frame: the lowest opaque rectangle around its first entry
    // narrower than the window (not the scrim or the toolbar).
    let first = entries.first().map_or(egui::Rect::NOTHING, |e| e.1);
    let bottom = super::test_support::shapes(&out)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r)
                if r.rect.contains_rect(first) && r.fill.a() == 255 && r.rect.width() < 1000.0 =>
            {
                Some(r.rect.bottom())
            }
            _ => None,
        })
        .fold(f32::MIN, f32::max);
    assert!(bottom > f32::MIN, "the menu's frame rectangle was found");
    (short, entries, row, bottom)
}

#[test]
fn a_row_menu_in_a_very_short_window_stays_inside_it() {
    let (short, drawn, _, bottom) = menu_in_short_window(40.0);
    assert!(!drawn.is_empty(), "the menu is drawn");
    // The menu's frame fits the window (its last visible entry is clipped).
    assert!(bottom <= short.bottom(), "{short:?}: frame to {bottom}");
}

#[test]
fn a_row_menu_opened_while_its_row_is_not_drawn_is_still_drawn() {
    let (short, drawn, row_drawn, _) = menu_in_short_window(40.0);
    assert!(!row_drawn, "the list is too short to draw the row");
    assert!(!drawn.is_empty(), "the menu takes keys, so it is drawn");
    assert!(short.contains_rect(drawn[0].1), "{drawn:?}");
}

/// Where the selected terminal's row (titled `target`) is drawn in the list, if it is.
fn target_row(out: &egui::FullOutput) -> Option<egui::Rect> {
    super::test_support::shapes(out)
        .into_iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text().contains("target") => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                // Not the preview's title.
                (r.right() < layout().list.right()).then_some(r)
            }
            _ => None,
        })
}

#[test]
fn the_row_menu_opens_beside_a_row_that_was_scrolled_away() {
    let mut app = with_forty_workspaces();
    let wheel = |dy: f32| {
        vec![
            Event::PointerMoved(pos2(300.0, 300.0)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, dy),
                phase: egui::TouchPhase::Move,
                modifiers: Modifiers::NONE,
                source: egui::MouseWheelSource::Wheel,
            },
        ]
    };
    let before = app.frame(FrameIn::new(vec![]).after(0.1));
    assert!(target_row(&before).is_some(), "the selected row is drawn");
    for _ in 0..6 {
        app.frame(FrameIn::new(wheel(-400.0)).after(0.1));
    }
    let away = app.frame(FrameIn::new(vec![]).after(0.1));
    assert!(
        target_row(&away).is_none(),
        "the selected row is scrolled away"
    );

    app.frame(key_frame(Key::Menu));
    let out = app.frame(FrameIn::new(vec![]).after(0.1));
    let row = target_row(&out).expect("the list scrolled the row into view");
    let entries = drawn_entries(&app, &out);
    let first = entries.first().expect("the menu is drawn").1;
    assert!(AREA.contains_rect(first), "{first:?}");
    // The menu opens beside the row where it is drawn now.
    assert!(
        first.top() > row.top() && first.top() - row.top() < 60.0,
        "menu at {first:?}, selected row at {row:?}"
    );
}

#[test]
fn an_open_row_menu_stays_at_its_place_while_its_row_is_scrolled_away() {
    let mut app = with_forty_workspaces();
    app.frame(key_frame(Key::Menu));
    let open = app.frame(FrameIn::new(vec![]).after(0.1));
    let placed = drawn_entries(&app, &open).first().expect("drawn").1;
    let wheel = vec![
        Event::PointerMoved(pos2(500.0, 300.0)),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -400.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        },
    ];
    for _ in 0..6 {
        app.frame(FrameIn::new(wheel.clone()).after(0.1));
    }
    let away = app.frame(FrameIn::new(vec![]).after(0.1));
    assert!(target_row(&away).is_none(), "the row is scrolled away");
    let now = drawn_entries(&app, &away);
    let first = now.first().expect("the menu is still drawn").1;
    assert!(AREA.contains_rect(first), "{first:?}");
    assert_eq!(first, placed, "it stays where it was");

    app.take_sent();
    app.frame(key_frame(Key::Enter));
    assert!(!app.take_sent().is_empty(), "its entry still runs");
}

/// [`with_forty_workspaces`] with crash protection off: the notice, then the
/// header of `witty`, the first row that can be selected. Drawn in a window of
/// `screen`, scrolled to its end.
fn scrolled_past_the_crash_notice(screen: Rect) -> ClientApp {
    let mut app = with_forty_workspaces();
    let mut view = forty_workspaces(&app);
    view.crash_protection_off = Some(CrashProtectionOffView::KeeperLost);
    app.overview_view(view);
    app.frame(FrameIn::idle().screen(screen).after(0.1));
    let out = app.frame(key_frame(Key::End).screen(screen));
    assert_eq!(in_list(&out, screen), (false, false), "scrolled to the end");
    app
}

/// Whether the crash notice (both its lines) and the header of `witty` (its
/// second line, the lower one) are wholly in view in the list of a window of
/// `screen`.
fn in_list(out: &egui::FullOutput, screen: Rect) -> (bool, bool) {
    let notice = CrashProtectionOffView::KeeperLost.lines();
    let shown = |line: &str| text_in_list(out, screen, line);
    (notice.into_iter().all(shown), shown("this window"))
}

/// Whether `text` is drawn wholly inside the list of a window of `screen`.
fn text_in_list(out: &egui::FullOutput, screen: Rect, text: &str) -> bool {
    let list = frame::layout(screen, screen, true).list;
    super::test_support::shapes(out)
        .into_iter()
        .any(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == text => {
                list.contains_rect(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => false,
        })
}

/// Six frames of the wheel turned down over the list.
fn wheel_down(app: &mut ClientApp) {
    let wheel = vec![
        Event::PointerMoved(pos2(300.0, 300.0)),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -400.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        },
    ];
    for _ in 0..6 {
        app.frame(FrameIn::new(wheel.clone()).after(0.1));
    }
}

#[test]
fn home_shows_the_rows_above_the_first_selectable_one() {
    let mut app = scrolled_past_the_crash_notice(AREA);
    let out = app.frame(key_frame(Key::Home));
    assert_eq!(in_list(&out, AREA), (true, true));
}

#[test]
fn arrow_up_to_the_first_selectable_row_shows_the_rows_above_it() {
    let mut app = scrolled_past_the_crash_notice(AREA);
    // The row after `witty`'s header, at the top of the list.
    app.overview.as_mut().expect("open").select(2);
    let out = app.frame(FrameIn::idle().after(0.1));
    assert_eq!(in_list(&out, AREA), (false, false));
    let out = app.frame(key_frame(Key::ArrowUp));
    assert_eq!(in_list(&out, AREA), (true, true));
}

#[test]
fn a_list_too_short_for_the_notice_too_shows_the_selected_row() {
    let short = Rect::from_min_size(AREA.min, egui::vec2(AREA.width(), 200.0));
    let mut app = scrolled_past_the_crash_notice(short);
    let tops = app.overview.as_ref().expect("open").row_tops();
    let h = frame::layout(short, short, true).list.height();
    assert!(
        tops[2] - tops[1] <= h && h < tops[2],
        "{h} {:?}",
        &tops[..3]
    );
    let out = app.frame(key_frame(Key::Home).screen(short));
    assert_eq!(in_list(&out, short), (false, true));
}

#[test]
fn a_wheel_scroll_away_from_the_first_selectable_row_stays() {
    let mut app = scrolled_past_the_crash_notice(AREA);
    app.frame(key_frame(Key::Home));
    wheel_down(&mut app);
    for _ in 0..3 {
        let out = app.frame(FrameIn::idle().after(0.1));
        assert_eq!(in_list(&out, AREA), (false, false));
    }
}

#[test]
fn typing_past_the_edge_of_a_focused_preview_keeps_the_cursor_in_the_box() {
    let mut app = previewing_nine(false, false, false);
    // A streamed terminal far wider than the preview box.
    let mut u = update(9, 1);
    u.cols = 400;
    u.rows = 24;
    app.overview.as_mut().expect("open").apply_preview(&u);
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::new(vec![]).after(0.1));
    let (_, grid) = app.overview_layout(AREA, AREA).expect("open");
    let (fit, _) = app.preview_fit(grid);
    // The cursor moves past the right edge.
    u.seq = 2;
    u.cursor.col = fit + 30;
    u.cursor.visible = true;
    app.overview.as_mut().expect("open").apply_preview(&u);
    let shown = app.preview_grid(grid).expect("a screen");
    assert!(shown.cursor.visible, "{:?}", shown.cursor);
    assert_eq!(shown.cursor.col, fit - 1);
    // What is painted stays inside the box.
    assert!(painted_and_prepared(&mut app).0);
}
