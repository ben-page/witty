//! Tests that a list submenu taller than the window scrolls inside it
//! (#379): in the bar, in the context menus and in menu mode, where the
//! highlighted row stays in view. Fixed menus never scroll.

use super::mode::MenuBarMode;
use super::tree::{Entry, EntryKind, TOP_MENUS};
use super::*;
use crate::chrome::ChromeColors;
use crate::command::{Command, SwitcherEntry, WindowFacts};
use crate::test_events::click_at;
use crate::test_frame::{Drawn, HeadlessUi};
use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, Ui, Vec2};
use witty_config::MenuPosition;
use witty_protocol::{TabId, TabView, WorkspaceId};

/// The bar tests' window.
pub(super) const SCREEN: Vec2 = egui::vec2(1440.0, 900.0);

/// The Tab menu's index in the bar.
pub(super) const TAB_MENU: usize = 3;

/// `n` tabs, "tab 0" to "tab n-1".
pub(super) fn tabs(n: u64) -> Vec<TabView> {
    (0..n)
        .map(|i| {
            let mut t = TabView::default();
            t.id = TabId::from(i + 1);
            t.title = witty_protocol::WireChars::cut(format!("tab {i}"));
            t
        })
        .collect()
}

/// This window's workspace "here", then `n` others, "workspace 0" to
/// "workspace n-1".
fn workspaces(n: u64) -> Vec<SwitcherEntry> {
    let entry = |id: u64, name: String, here: bool| SwitcherEntry {
        id: WorkspaceId::from(id),
        name,
        here,
        elsewhere: false,
        needs_you: 0,
    };
    std::iter::once(entry(1, "here".to_owned(), true))
        .chain((0..n).map(|i| entry(i + 2, format!("workspace {i}"), false)))
        .collect()
}

/// A window with a workspace, `tabs` (the first active) and `workspaces`.
pub(super) fn facts<'a>(tabs: &'a [TabView], workspaces: &'a [SwitcherEntry]) -> WindowFacts<'a> {
    WindowFacts {
        tabs,
        active_tab: tabs.first().map(|t| t.id),
        workspaces,
        has_workspace: true,
        workspace: Some(WorkspaceId::from(1)),
        ..WindowFacts::empty()
    }
}

fn crisp_dark() -> ChromeColors {
    crate::chrome::chrome_colors(&witty_config::scheme("crisp-dark").unwrap())
}

/// One frame of the menu bar in `mode` with `highlight`, at the window's
/// top: what it picked and what it drew.
fn bar_frame(
    h: &mut HeadlessUi,
    cx: &WindowFacts<'_>,
    mode: &MenuBarMode,
    highlight: Option<usize>,
    events: Vec<Event>,
) -> (Option<MenuPick>, Drawn) {
    bar_frame_at(h, MenuPosition::Top, cx, mode, highlight, events)
}

/// One frame of the menu bar in `mode` with `highlight`, as the window's
/// strip on `side`: what it picked and what it drew. The bar's rect is
/// kept for [`bar_rect`].
pub(super) fn bar_frame_at(
    h: &mut HeadlessUi,
    side: MenuPosition,
    cx: &WindowFacts<'_>,
    mode: &MenuBarMode,
    highlight: Option<usize>,
    events: Vec<Event>,
) -> (Option<MenuPick>, Drawn) {
    let colors = crisp_dark();
    let mut picked = None;
    let overview = OverviewButton {
        count: 0,
        open: false,
        shown: false,
    };
    let drawn = h.frame(events, |ui| {
        let panel = match side {
            MenuPosition::Bottom => egui::Panel::bottom("witty-menu"),
            _ => egui::Panel::top("witty-menu"),
        };
        let shown = panel
            .frame(crate::chrome::menu_frame(&colors))
            .show_separator_line(false)
            .show(ui, |ui| {
                let hints = hints::HintFacts {
                    witty_mode: true,
                    hints: witty_config::MenuHints::Always,
                    held: false,
                };
                picked = menu_bar(ui, cx, mode, highlight, &colors, overview, hints);
            });
        let rect = shown.response.rect;
        ui.data_mut(|d| d.insert_temp(bar_rect_id(), rect));
    });
    (picked, drawn)
}

/// Where [`bar_frame_at`] keeps the bar's rect.
fn bar_rect_id() -> egui::Id {
    egui::Id::unique("test-menu-bar-rect")
}

/// The menu bar's rect in the last [`bar_frame_at`] frame.
pub(super) fn bar_rect(h: &HeadlessUi) -> Rect {
    h.ctx
        .data(|d| d.get_temp(bar_rect_id()))
        .expect("a bar frame ran")
}

/// Whether the frame drew the text `text`.
pub(super) fn drew(drawn: &Drawn, text: &str) -> bool {
    drawn
        .shapes
        .iter()
        .any(|cs| matches!(&cs.shape, egui::Shape::Text(t) if t.galley.text() == text))
}

/// The rect of every area shown last frame: the panels and each open
/// drop-down.
pub(super) fn area_rects(h: &HeadlessUi) -> Vec<Rect> {
    h.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter_map(|l| m.area_rect(l.id))
            .collect()
    })
}

/// Asserts every area shown last frame lies inside the window.
pub(super) fn assert_inside_the_window(h: &HeadlessUi) {
    let screen = Rect::from_min_size(Pos2::ZERO, h.screen);
    for r in area_rects(h) {
        assert!(screen.contains_rect(r), "{r:?} is outside {screen:?}");
    }
}

/// A wheel turn of one page down, over `at`.
pub(super) fn page_down(at: Pos2) -> Vec<Event> {
    vec![
        Event::PointerMoved(at),
        Event::MouseWheel {
            unit: MouseWheelUnit::Page,
            delta: egui::vec2(0.0, -1.0),
            phase: egui::TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        },
    ]
}

#[test]
fn only_the_lists_a_window_has_are_marked_as_lists() {
    let tabs = tabs(2);
    let ws = workspaces(1);
    let cx = facts(&tabs, &ws);
    let mut lists = Vec::new();
    let mut fixed = Vec::new();
    for top in TOP_MENUS {
        for e in menu_entries(top, &cx) {
            if let EntryKind::Submenu(_) = e.kind {
                if e.list {
                    lists.push(e.label);
                } else {
                    fixed.push(e.label);
                }
            }
        }
    }
    assert_eq!(
        lists,
        [
            "Split with Profile",
            "Move Pane to Workspace",
            "New Tab with Profile",
            "Go to Tab",
            "Recently Closed",
            "Switch to Workspace",
            "Move Tab to Workspace",
        ]
    );
    assert_eq!(fixed, ["Focus Pane", "Swap Pane", "Tab Position"]);
    // An entry is not a list unless it is made one.
    assert!(!Entry::submenu("More", vec![]).list);
}

#[test]
fn go_to_tab_with_two_hundred_tabs_fits_the_window_and_scrolls() {
    let tabs = tabs(200);
    let cx = facts(&tabs, &[]);
    let mut h = HeadlessUi::new(SCREEN);
    let off = MenuBarMode::Off;
    let frame = |h: &mut HeadlessUi, events| bar_frame(h, &cx, &off, None, events).1;
    let settle = |h: &mut HeadlessUi, events| {
        let _ = frame(h, events);
        let mut drawn = Drawn::default();
        for _ in 0..12 {
            drawn = frame(h, vec![]);
        }
        drawn
    };
    let title = settle(&mut h, vec![]).text_rect("Tab").center();
    let go = settle(&mut h, click_at(title))
        .text_rect("Go to Tab")
        .center();
    let open = settle(&mut h, vec![Event::PointerMoved(go)]);
    // The first row's key is a badge before it: the label is alone.
    assert!(drew(&open, "tab 0"), "Go to Tab did not open");
    assert_inside_the_window(&h);
    // The wheel reaches the last tab (past the 36th, no key).
    let first = open.text_rect("tab 0").center();
    let mut drawn = open;
    for _ in 0..40 {
        if drew(&drawn, "tab 199") {
            break;
        }
        drawn = settle(&mut h, page_down(first));
    }
    assert!(drew(&drawn, "tab 199"), "the last tab is out of reach");
    let screen = Rect::from_min_size(Pos2::ZERO, h.screen);
    assert!(screen.contains_rect(drawn.text_rect("tab 199")));
    assert_inside_the_window(&h);
}

#[test]
fn a_context_menu_list_fits_the_window_and_scrolls() {
    let tabs = tabs(2);
    let ws = workspaces(200);
    let cx = WindowFacts {
        active_tab: Some(tabs[1].id),
        ..facts(&tabs, &ws)
    };
    let styles = crate::chrome::menu_styles(&HeadlessUi::new(SCREEN).ctx, &crisp_dark());
    let mut h = HeadlessUi::new(egui::vec2(800.0, 600.0));
    let mut menu = |ui: &mut Ui| {
        egui::CentralPanel::default().show(ui, |ui| tab_menu(ui, &cx, &styles));
    };
    let mut settle = |h: &mut HeadlessUi, events| {
        let _ = h.frame(events, &mut menu);
        let mut drawn = Drawn::default();
        for _ in 0..12 {
            drawn = h.frame(vec![], &mut menu);
        }
        drawn
    };
    let row = settle(&mut h, vec![])
        .text_rect("Move to Workspace")
        .center();
    let _ = settle(&mut h, vec![Event::PointerMoved(row)]);
    let open = settle(&mut h, click_at(row));
    assert!(drew(&open, "workspace 0"), "Move to Workspace did not open");
    assert_inside_the_window(&h);
    let first = open.text_rect("workspace 0").center();
    let mut drawn = open;
    for _ in 0..40 {
        if drew(&drawn, "New Workspace") {
            break;
        }
        drawn = settle(&mut h, page_down(first));
    }
    assert!(
        drew(&drawn, "workspace 199"),
        "the last workspace is out of reach"
    );
    assert!(
        drew(&drawn, "New Workspace"),
        "New Workspace is out of reach"
    );
    assert_inside_the_window(&h);
}

#[test]
fn in_menu_mode_the_highlighted_row_of_a_long_list_stays_in_view() {
    let tabs = tabs(200);
    let cx = facts(&tabs, &[]);
    let go = menu_entries(&TOP_MENUS[TAB_MENU], &cx)
        .iter()
        .position(|e| e.label == "Go to Tab")
        .unwrap();
    let mode = MenuBarMode::Open(vec![TAB_MENU, go]);
    let mut h = HeadlessUi::new(SCREEN);
    let screen = Rect::from_min_size(Pos2::ZERO, h.screen);
    let settled = |h: &mut HeadlessUi, highlight| {
        let mut drawn = Drawn::default();
        for _ in 0..12 {
            drawn = bar_frame(h, &cx, &mode, highlight, vec![]).1;
        }
        drawn
    };
    // Rows past the 36th have no key; every row's label is alone.
    let drawn = settled(&mut h, Some(199));
    assert!(
        drew(&drawn, "tab 199"),
        "the highlighted last tab is not drawn"
    );
    assert!(screen.contains_rect(drawn.text_rect("tab 199")));
    assert_inside_the_window(&h);
    // Back to the first row: it scrolls back into view.
    let drawn = settled(&mut h, Some(0));
    assert!(
        drew(&drawn, "tab 0"),
        "the highlighted first tab is not drawn"
    );
    assert!(screen.contains_rect(drawn.text_rect("tab 0")));
}

#[test]
fn in_menu_mode_the_wheel_can_scroll_away_from_the_highlight() {
    let tabs = tabs(200);
    let cx = facts(&tabs, &[]);
    let go = menu_entries(&TOP_MENUS[TAB_MENU], &cx)
        .iter()
        .position(|e| e.label == "Go to Tab")
        .unwrap();
    let mode = MenuBarMode::Open(vec![TAB_MENU, go]);
    let mut h = HeadlessUi::new(SCREEN);
    // Long enough for the wheel's scroll animation to end (about 20
    // frames), after which a highlight kept in view every frame snaps back.
    let settled = |h: &mut HeadlessUi, events: Vec<Event>| {
        let mut drawn = bar_frame(h, &cx, &mode, Some(199), events).1;
        for _ in 0..40 {
            drawn = bar_frame(h, &cx, &mode, Some(199), vec![]).1;
        }
        drawn
    };
    let drawn = settled(&mut h, vec![]);
    let at = drawn.text_rect("tab 199").center();
    // The highlight was brought into view once; the wheel then wins.
    let mut wheel = page_down(at);
    if let Event::MouseWheel { delta, .. } = &mut wheel[1] {
        *delta = egui::vec2(0.0, 1.0);
    }
    let drawn = settled(&mut h, wheel);
    assert!(
        !drew(&drawn, "tab 199"),
        "the list snapped back to the highlight"
    );
}

#[test]
fn reopening_menu_mode_brings_the_same_highlight_back_into_view() {
    let tabs = tabs(200);
    let cx = facts(&tabs, &[]);
    let go = menu_entries(&TOP_MENUS[TAB_MENU], &cx)
        .iter()
        .position(|e| e.label == "Go to Tab")
        .unwrap();
    let mode = MenuBarMode::Open(vec![TAB_MENU, go]);
    let mut h = HeadlessUi::new(SCREEN);
    let settled = |h: &mut HeadlessUi, mode: &MenuBarMode, events: Vec<Event>| {
        let mut drawn = bar_frame(h, &cx, mode, Some(199), events).1;
        for _ in 0..40 {
            drawn = bar_frame(h, &cx, mode, Some(199), vec![]).1;
        }
        drawn
    };
    let at = settled(&mut h, &mode, vec![]).text_rect("tab 199").center();
    let mut wheel = page_down(at);
    if let Event::MouseWheel { delta, .. } = &mut wheel[1] {
        *delta = egui::vec2(0.0, 1.0);
    }
    let away = settled(&mut h, &mode, wheel);
    assert!(!drew(&away, "tab 199"), "the wheel did not scroll away");
    // Menu mode ends, then starts again on the same highlight.
    let _ = settled(&mut h, &MenuBarMode::Off, vec![]);
    let drawn = settled(&mut h, &mode, vec![]);
    assert!(
        drew(&drawn, "tab 199"),
        "the list kept the wheel's scroll, not the highlight"
    );
}

#[test]
fn in_menu_mode_a_short_list_is_drawn_as_before() {
    // Two tabs: Go to Tab's drop-down keeps the place and the size it had
    // before lists could scroll (measured then, plus the 1 px popup edge): the drop-down 194 by 70,
    // its first row 7 below Go to Tab and, since the letters are badges before the labels, its label
    // 215 right of Go to Tab's (218 when the letter began the label's text).
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let entries = menu_entries(&TOP_MENUS[TAB_MENU], &cx);
    let go = entries.iter().position(|e| e.label == "Go to Tab").unwrap();
    let mode = MenuBarMode::Open(vec![TAB_MENU, go]);
    let mut h = HeadlessUi::new(SCREEN);
    let mut drawn = Drawn::default();
    for _ in 0..12 {
        drawn = bar_frame(&mut h, &cx, &mode, Some(0), vec![]).1;
    }
    let parent = drawn.text_rect("Go to Tab");
    let first = drawn.text_rect("tab 0");
    assert_eq!(first.min - parent.min, egui::vec2(215.0, 7.0));
    let popup: Vec<Vec2> = area_rects(&h)
        .into_iter()
        .filter(|r| r.contains_rect(first) && r.width() < h.screen.x)
        .map(|r| r.size())
        .collect();
    assert_eq!(popup, [egui::vec2(194.0, 70.0)]);
}

#[test]
fn a_bar_pick_inside_a_scrolled_list_still_runs() {
    let tabs = tabs(200);
    let cx = facts(&tabs, &[]);
    let go = menu_entries(&TOP_MENUS[TAB_MENU], &cx)
        .iter()
        .position(|e| e.label == "Go to Tab")
        .unwrap();
    let mode = MenuBarMode::Open(vec![TAB_MENU, go]);
    let mut h = HeadlessUi::new(SCREEN);
    let mut drawn = Drawn::default();
    for _ in 0..12 {
        drawn = bar_frame(&mut h, &cx, &mode, Some(199), vec![]).1;
    }
    let at = drawn.text_rect("tab 199").center();
    let _ = bar_frame(&mut h, &cx, &mode, Some(199), vec![Event::PointerMoved(at)]);
    let (picked, _) = bar_frame(&mut h, &cx, &mode, Some(199), click_at(at));
    assert_eq!(
        picked,
        Some(MenuPick::Run(Command::SelectTab(TabId::from(200))))
    );
}
