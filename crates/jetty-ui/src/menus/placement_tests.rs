//! Tests that a menu bar at the window's bottom opens its drop-downs above
//! it: by mouse and in menu mode, a submenu beside its entry, and a long
//! list fitted into the room above the bar, all inside the window.

use super::mode::MenuBarMode;
use super::opening::opens_upward;
use super::scroll_tests::{
    SCREEN, TAB_MENU, area_rects, assert_inside_the_window, bar_frame_at, bar_rect, drew, facts,
    page_down, tabs,
};
use super::*;
use crate::command::WindowFacts;
use crate::test_events::click_at;
use crate::test_frame::{Drawn, HeadlessUi};
use egui::{Event, Pos2, Rect};
use jetty_config::MenuPosition;

/// Frames run after a menu opens, for egui to size it and place it.
const SETTLE: usize = 4;

/// One frame of a bottom bar with `events`, then [`SETTLE`] more: what the
/// last drew.
fn settle(
    h: &mut HeadlessUi,
    cx: &WindowFacts<'_>,
    mode: &MenuBarMode,
    highlight: Option<usize>,
    events: Vec<Event>,
) -> Drawn {
    let mut drawn = bar_frame_at(h, MenuPosition::Bottom, cx, mode, highlight, events).1;
    for _ in 0..SETTLE {
        drawn = bar_frame_at(h, MenuPosition::Bottom, cx, mode, highlight, vec![]).1;
    }
    drawn
}

/// The open drop-downs' rects: every area shown last frame but the
/// window's own.
fn drop_downs(h: &HeadlessUi) -> Vec<Rect> {
    area_rects(h)
        .into_iter()
        .filter(|r| r.width() < h.screen.x)
        .collect()
}

/// Asserts at least one drop-down is open, and every one ends on or above
/// the bar's top.
fn assert_above_the_bar(h: &HeadlessUi) {
    let bar = bar_rect(h);
    let open = drop_downs(h);
    assert!(!open.is_empty(), "no drop-down is open");
    for r in open {
        assert!(
            r.max.y <= bar.min.y + 0.5,
            "{r:?} runs over the bar {bar:?}"
        );
    }
}

/// The index of the Tab menu's entry `label`.
fn tab_menu_entry(cx: &WindowFacts<'_>, label: &str) -> usize {
    menu_entries(&tree::TOP_MENUS[TAB_MENU], cx)
        .iter()
        .position(|e| e.label == label)
        .unwrap_or_else(|| panic!("no {label:?} in the Tab menu"))
}

/// Asserts the Tab menu is open above the bar, in its usual order.
fn assert_tab_menu_above(h: &HeadlessUi, drawn: &Drawn) {
    assert!(drew(drawn, "New Tab"), "the Tab menu did not open");
    assert_inside_the_window(h);
    let bar = bar_rect(h);
    let new_tab = drawn.text_rect("New Tab");
    let menu: Vec<Rect> = drop_downs(h)
        .into_iter()
        .filter(|r| r.contains_rect(new_tab))
        .collect();
    assert_eq!(menu.len(), 1, "the Tab menu's area: {menu:?}");
    assert!(
        menu[0].max.y <= bar.min.y + 0.5,
        "the Tab menu {:?} runs over the bar {bar:?}",
        menu[0]
    );
    assert!(
        new_tab.max.y <= drawn.text_rect("Tab Position").min.y,
        "New Tab is not drawn above Tab Position"
    );
}

#[test]
fn opens_upward_is_true_only_below_the_middle() {
    let window = Rect::from_min_size(Pos2::ZERO, SCREEN);
    let top = Rect::from_min_max(Pos2::ZERO, egui::pos2(SCREEN.x, 30.0));
    let bottom = Rect::from_min_max(egui::pos2(0.0, SCREEN.y - 30.0), SCREEN.to_pos2());
    assert!(!opens_upward(top, window));
    assert!(opens_upward(bottom, window));
}

#[test]
fn a_menu_clicked_open_from_a_bottom_bar_opens_above_it() {
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let off = MenuBarMode::Off;
    let mut h = HeadlessUi::new(SCREEN);
    let title = settle(&mut h, &cx, &off, None, vec![])
        .text_rect("Tab")
        .center();
    let drawn = settle(&mut h, &cx, &off, None, click_at(title));
    assert_tab_menu_above(&h, &drawn);
}

#[test]
fn menu_mode_opens_above_a_bottom_bar() {
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let mode = MenuBarMode::Open(vec![TAB_MENU]);
    let mut h = HeadlessUi::new(SCREEN);
    let drawn = settle(&mut h, &cx, &mode, Some(0), vec![]);
    assert_tab_menu_above(&h, &drawn);
}

#[test]
fn a_submenu_from_a_bottom_bar_stays_on_screen() {
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let position = tab_menu_entry(&cx, "Tab Position");
    let mode = MenuBarMode::Open(vec![TAB_MENU, position]);
    let mut h = HeadlessUi::new(SCREEN);
    let drawn = settle(&mut h, &cx, &mode, Some(0), vec![]);
    assert!(drew(&drawn, "Bottom"), "Tab Position did not open");
    assert_eq!(drop_downs(&h).len(), 2, "{:?}", drop_downs(&h));
    assert_inside_the_window(&h);
    assert_above_the_bar(&h);
}

#[test]
fn a_long_list_from_a_bottom_bar_fits_above_it_and_scrolls() {
    let tabs = tabs(200);
    let cx = facts(&tabs, &[]);
    let off = MenuBarMode::Off;
    let mut h = HeadlessUi::new(SCREEN);
    // By mouse: the Tab menu, then Go to Tab on hover.
    let title = settle(&mut h, &cx, &off, None, vec![])
        .text_rect("Tab")
        .center();
    let go = settle(&mut h, &cx, &off, None, click_at(title))
        .text_rect("Go to Tab")
        .center();
    let drawn = settle(&mut h, &cx, &off, None, vec![Event::PointerMoved(go)]);
    assert!(drew(&drawn, "tab 0"), "Go to Tab did not open");
    assert_eq!(drop_downs(&h).len(), 2, "{:?}", drop_downs(&h));
    assert_inside_the_window(&h);
    assert_above_the_bar(&h);
    // The wheel reaches the last tab, still above the bar.
    let first = drawn.text_rect("tab 0").center();
    let mut drawn = drawn;
    for _ in 0..40 {
        if drew(&drawn, "tab 199") {
            break;
        }
        drawn = settle(&mut h, &cx, &off, None, page_down(first));
    }
    assert!(drew(&drawn, "tab 199"), "the last tab is out of reach");
    assert!(drawn.text_rect("tab 199").max.y <= bar_rect(&h).min.y);
    assert_inside_the_window(&h);
    assert_above_the_bar(&h);

    // In menu mode, the highlight on the last row.
    let go = tab_menu_entry(&cx, "Go to Tab");
    let mode = MenuBarMode::Open(vec![TAB_MENU, go]);
    let mut h = HeadlessUi::new(SCREEN);
    let mut drawn = settle(&mut h, &cx, &mode, Some(199), vec![]);
    // Long enough for the list to scroll to its highlight.
    for _ in 0..8 {
        drawn = bar_frame_at(&mut h, MenuPosition::Bottom, &cx, &mode, Some(199), vec![]).1;
    }
    assert!(
        drew(&drawn, "tab 199"),
        "the highlighted last tab is not drawn"
    );
    let window = Rect::from_min_size(Pos2::ZERO, h.screen);
    assert!(window.contains_rect(drawn.text_rect("tab 199")));
    assert!(drawn.text_rect("tab 199").max.y <= bar_rect(&h).min.y);
    assert_eq!(drop_downs(&h).len(), 2, "{:?}", drop_downs(&h));
    assert_inside_the_window(&h);
    assert_above_the_bar(&h);
}

#[test]
fn hovering_another_title_switches_the_open_menu_at_either_edge() {
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let off = MenuBarMode::Off;
    // The first entry of each of the first two menus.
    let first = |i: usize| menu_entries(&tree::TOP_MENUS[i], &cx)[0].label.clone();
    let (file_entry, edit_entry) = (first(0), first(1));
    for side in [MenuPosition::Top, MenuPosition::Bottom] {
        let mut h = HeadlessUi::new(SCREEN);
        let frames = |h: &mut HeadlessUi, events: Vec<Event>| {
            let mut drawn = bar_frame_at(h, side, &cx, &off, None, events).1;
            for _ in 0..SETTLE {
                drawn = bar_frame_at(h, side, &cx, &off, None, vec![]).1;
            }
            drawn
        };
        let bar = frames(&mut h, vec![]);
        let (file, edit) = (
            bar.text_rect("File").center(),
            bar.text_rect("Edit").center(),
        );
        // Hovering a title with no menu open opens nothing.
        let drawn = frames(&mut h, vec![Event::PointerMoved(edit)]);
        assert!(!drew(&drawn, &edit_entry), "{side:?}: a hover opened Edit");
        let drawn = frames(&mut h, click_at(file));
        assert!(drew(&drawn, &file_entry), "{side:?}: File did not open");
        let drawn = frames(&mut h, vec![Event::PointerMoved(edit)]);
        assert!(
            drew(&drawn, &edit_entry),
            "{side:?}: Edit did not open on hover"
        );
        assert!(!drew(&drawn, &file_entry), "{side:?}: File stayed open");
        assert_eq!(drop_downs(&h).len(), 1, "{side:?}: {:?}", drop_downs(&h));
    }
}

/// The gap egui's menus leave between a menu's frame and its submenu's
/// ([`MenuConfig`](egui::containers::menu::MenuConfig)'s default, which the
/// chrome's menu config keeps).
const SUBMENU_GAP: f32 = 2.0;

/// [`settle`] for a bar on `side`, with no menu mode.
fn settle_mouse(
    h: &mut HeadlessUi,
    side: MenuPosition,
    cx: &WindowFacts<'_>,
    events: Vec<Event>,
) -> Drawn {
    let off = MenuBarMode::Off;
    let mut drawn = bar_frame_at(h, side, cx, &off, None, events).1;
    for _ in 0..SETTLE {
        drawn = bar_frame_at(h, side, cx, &off, None, vec![]).1;
    }
    drawn
}

/// The bar on `side` with the Tab menu clicked open: what the last frame
/// drew.
fn tab_menu_clicked_open(h: &mut HeadlessUi, side: MenuPosition, cx: &WindowFacts<'_>) -> Drawn {
    let title = settle_mouse(h, side, cx, vec![]).text_rect("Tab").center();
    let drawn = settle_mouse(h, side, cx, click_at(title));
    assert!(
        drew(&drawn, "New Tab"),
        "{side:?}: the Tab menu did not open"
    );
    drawn
}

/// The open drop-down that holds the text `text`.
fn drop_down_with(h: &HeadlessUi, drawn: &Drawn, text: &str) -> Rect {
    let at = drawn.text_rect(text);
    let found: Vec<Rect> = drop_downs(h)
        .into_iter()
        .filter(|r| r.contains_rect(at))
        .collect();
    assert_eq!(found.len(), 1, "the drop-down holding {text:?}: {found:?}");
    found[0]
}

/// Which side of its drop-down a submenu opens on.
#[derive(Clone, Copy, Debug)]
enum Beside {
    Right,
    Left,
}

/// Asserts the submenu holding `row` (one of its rows), opened from the
/// Tab menu's entry `entry`, lies beside the Tab menu on `side` with the
/// menus' gap between them, its `row` on its entry's line, and returns its
/// rect.
fn assert_submenu_beside(
    h: &HeadlessUi,
    drawn: &Drawn,
    entry: &str,
    row: &str,
    side: Beside,
) -> Rect {
    assert_eq!(drop_downs(h).len(), 2, "{:?}", drop_downs(h));
    assert_inside_the_window(h);
    let menu = drop_down_with(h, drawn, "New Tab");
    let sub = drop_down_with(h, drawn, row);
    match side {
        Beside::Right => assert!(
            (sub.min.x - (menu.max.x + SUBMENU_GAP)).abs() < 0.5,
            "{sub:?} is not just right of the menu {menu:?}"
        ),
        Beside::Left => assert!(
            (sub.max.x - (menu.min.x - SUBMENU_GAP)).abs() < 0.5,
            "{sub:?} is not just left of the menu {menu:?}"
        ),
    }
    let (entry_y, row_y) = (
        drawn.text_rect(entry).center().y,
        drawn.text_rect(row).center().y,
    );
    assert!(
        (entry_y - row_y).abs() < 0.5,
        "{row:?} at y {row_y} is not on {entry:?}'s line at y {entry_y}"
    );
    sub
}

/// Asserts the submenu `sub`, opened from the Tab menu, opened upward from
/// a bottom bar: it ends no lower than the Tab menu (whose frame is as
/// deep as its own below its entry's row) and above the bar, and begins
/// above `entry`.
fn assert_upward(h: &HeadlessUi, drawn: &Drawn, sub: Rect, entry: &str) {
    let menu = drop_down_with(h, drawn, "New Tab");
    let bar = bar_rect(h);
    assert!(
        sub.max.y <= menu.max.y + 0.5,
        "{sub:?} reaches below the menu {menu:?}"
    );
    assert!(
        sub.max.y <= bar.min.y + 0.5,
        "{sub:?} runs over the bar {bar:?}"
    );
    assert!(
        sub.min.y < drawn.text_rect(entry).min.y,
        "{sub:?} does not open upward from {entry:?}"
    );
}

#[test]
fn a_short_submenu_hovered_open_from_a_bottom_bar_opens_upward_beside_its_entry() {
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let mut h = HeadlessUi::new(SCREEN);
    let menu = tab_menu_clicked_open(&mut h, MenuPosition::Bottom, &cx);
    let entry = menu.text_rect("Tab Position").center();
    let drawn = settle_mouse(
        &mut h,
        MenuPosition::Bottom,
        &cx,
        vec![Event::PointerMoved(entry)],
    );
    assert!(drew(&drawn, "Bottom"), "Tab Position did not open on hover");
    let sub = assert_submenu_beside(&h, &drawn, "Tab Position", "Bottom", Beside::Right);
    assert_upward(&h, &drawn, sub, "Tab Position");
}

#[test]
fn a_short_list_hovered_open_from_a_bottom_bar_opens_upward_beside_its_entry() {
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let mut h = HeadlessUi::new(SCREEN);
    let menu = tab_menu_clicked_open(&mut h, MenuPosition::Bottom, &cx);
    let entry = menu.text_rect("Go to Tab").center();
    let drawn = settle_mouse(
        &mut h,
        MenuPosition::Bottom,
        &cx,
        vec![Event::PointerMoved(entry)],
    );
    assert!(drew(&drawn, "tab 0"), "Go to Tab did not open on hover");
    let sub = assert_submenu_beside(&h, &drawn, "Go to Tab", "tab 1", Beside::Right);
    assert_upward(&h, &drawn, sub, "Go to Tab");
}

#[test]
fn a_submenu_with_no_room_on_its_right_opens_upward_on_the_left() {
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    // The Tab menu's right edge is about 460 points in; its submenu needs
    // about another 100.
    let mut h = HeadlessUi::new(egui::vec2(520.0, SCREEN.y));
    let menu = tab_menu_clicked_open(&mut h, MenuPosition::Bottom, &cx);
    let entry = menu.text_rect("Tab Position").center();
    let drawn = settle_mouse(
        &mut h,
        MenuPosition::Bottom,
        &cx,
        vec![Event::PointerMoved(entry)],
    );
    assert!(drew(&drawn, "Bottom"), "Tab Position did not open on hover");
    let sub = assert_submenu_beside(&h, &drawn, "Tab Position", "Bottom", Beside::Left);
    assert_upward(&h, &drawn, sub, "Tab Position");
}

#[test]
fn hovering_another_entry_closes_a_bottom_bar_s_open_submenu() {
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let side = MenuPosition::Bottom;
    let mut h = HeadlessUi::new(SCREEN);
    let menu = tab_menu_clicked_open(&mut h, side, &cx);
    let at = |label: &str| menu.text_rect(label).center();
    let drawn = settle_mouse(
        &mut h,
        side,
        &cx,
        vec![Event::PointerMoved(at("Go to Tab"))],
    );
    assert!(drew(&drawn, "tab 0"), "Go to Tab did not open on hover");
    // Another submenu's entry: Go to Tab closes and Tab Position opens.
    let drawn = settle_mouse(
        &mut h,
        side,
        &cx,
        vec![Event::PointerMoved(at("Tab Position"))],
    );
    assert!(!drew(&drawn, "tab 0"), "Go to Tab stayed open");
    assert!(drew(&drawn, "Bottom"), "Tab Position did not open on hover");
    let sub = assert_submenu_beside(&h, &drawn, "Tab Position", "Bottom", Beside::Right);
    assert_upward(&h, &drawn, sub, "Tab Position");
    // A plain entry: Tab Position closes, the Tab menu stays.
    let drawn = settle_mouse(&mut h, side, &cx, vec![Event::PointerMoved(at("New Tab"))]);
    assert!(!drew(&drawn, "Bottom"), "Tab Position stayed open");
    assert!(drew(&drawn, "New Tab"), "the Tab menu closed");
    assert_eq!(drop_downs(&h).len(), 1, "{:?}", drop_downs(&h));
}

#[test]
fn a_click_in_a_bottom_bar_s_submenu_runs_its_entry_and_closes_every_menu() {
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let side = MenuPosition::Bottom;
    let off = MenuBarMode::Off;
    let position = tab_menu_entry(&cx, "Tab Position");
    let expected = match &menu_entries(&tree::TOP_MENUS[TAB_MENU], &cx)[position].kind {
        tree::EntryKind::Submenu(rows) => rows
            .iter()
            .find(|e| e.label == "Bottom")
            .and_then(tree::Entry::runs)
            .expect("Tab Position's Bottom runs a command"),
        other => panic!("Tab Position is {other:?}"),
    };
    let mut h = HeadlessUi::new(SCREEN);
    let menu = tab_menu_clicked_open(&mut h, side, &cx);
    let entry = menu.text_rect("Tab Position").center();
    let drawn = settle_mouse(&mut h, side, &cx, vec![Event::PointerMoved(entry)]);
    let bottom = drawn.text_rect("Bottom").center();
    // Along the entry's line into the submenu, then a click.
    settle_mouse(&mut h, side, &cx, vec![Event::PointerMoved(bottom)]);
    let (picked, _) = bar_frame_at(&mut h, side, &cx, &off, None, click_at(bottom));
    assert_eq!(picked, Some(MenuPick::Run(expected)));
    let drawn = settle_mouse(&mut h, side, &cx, vec![]);
    assert!(!drew(&drawn, "New Tab"), "the Tab menu stayed open");
    assert!(drop_downs(&h).is_empty(), "{:?}", drop_downs(&h));
}

#[test]
fn a_top_bar_s_submenu_still_opens_downward_beside_its_entry() {
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let mut h = HeadlessUi::new(SCREEN);
    let menu = tab_menu_clicked_open(&mut h, MenuPosition::Top, &cx);
    let entry = menu.text_rect("Tab Position").center();
    let drawn = settle_mouse(
        &mut h,
        MenuPosition::Top,
        &cx,
        vec![Event::PointerMoved(entry)],
    );
    assert!(drew(&drawn, "Bottom"), "Tab Position did not open on hover");
    // Its first row, Top, on the entry's line: it opens downward.
    let sub = assert_submenu_beside(&h, &drawn, "Tab Position", "Top", Beside::Right);
    assert!(sub.max.y > drawn.text_rect("Tab Position").max.y);
}

#[test]
fn an_arrow_right_opens_a_bottom_bar_s_focused_submenu_upward() {
    use crate::test_events::tap;
    let tabs = tabs(2);
    let cx = facts(&tabs, &[]);
    let side = MenuPosition::Bottom;
    let mut h = HeadlessUi::new(SCREEN);
    let menu = tab_menu_clicked_open(&mut h, side, &cx);
    // The pointer rests on a plain entry; an arrow up from no focus
    // focuses the menu's last entry, Tab Position.
    settle_mouse(
        &mut h,
        side,
        &cx,
        vec![Event::PointerMoved(menu.text_rect("New Tab").center())],
    );
    settle_mouse(&mut h, side, &cx, tap(egui::Key::ArrowUp));
    let drawn = settle_mouse(&mut h, side, &cx, tap(egui::Key::ArrowRight));
    assert!(
        drew(&drawn, "Bottom"),
        "an arrow right did not open Tab Position"
    );
    let sub = assert_submenu_beside(&h, &drawn, "Tab Position", "Bottom", Beside::Right);
    assert_upward(&h, &drawn, sub, "Tab Position");
}

#[test]
fn a_submenu_with_no_room_on_either_side_still_ends_on_its_entry() {
    // Titles of wide letters: Go to Tab is wider than the room on either
    // side of the Tab menu in this window.
    let tabs: Vec<_> = tabs(2)
        .into_iter()
        .enumerate()
        .map(|(i, mut t)| {
            let title = format!("tab {i} {}", "W".repeat(25));
            t.title = jetty_protocol::WireChars::cut(title);
            t
        })
        .collect();
    let last = tabs[1].title.to_string();
    let cx = facts(&tabs, &[]);
    let mut h = HeadlessUi::new(egui::vec2(700.0, SCREEN.y));
    let menu = tab_menu_clicked_open(&mut h, MenuPosition::Bottom, &cx);
    let entry = menu.text_rect("Go to Tab").center();
    let drawn = settle_mouse(
        &mut h,
        MenuPosition::Bottom,
        &cx,
        vec![Event::PointerMoved(entry)],
    );
    assert!(drew(&drawn, &last), "Go to Tab did not open on hover");
    assert_eq!(drop_downs(&h).len(), 2, "{:?}", drop_downs(&h));
    assert_inside_the_window(&h);
    let tab_menu = drop_down_with(&h, &drawn, "New Tab");
    let sub = drop_down_with(&h, &drawn, &last);
    assert!(
        sub.width() + SUBMENU_GAP > tab_menu.min.x
            && tab_menu.max.x + SUBMENU_GAP + sub.width() > h.screen.x,
        "{sub:?} fits beside {tab_menu:?}: the test does not test it"
    );
    let (entry_y, row_y) = (
        drawn.text_rect("Go to Tab").center().y,
        drawn.text_rect(&last).center().y,
    );
    assert!(
        (entry_y - row_y).abs() < 0.5,
        "the last tab at y {row_y} is not on Go to Tab's line at y {entry_y}"
    );
    assert_upward(&h, &drawn, sub, "Go to Tab");
}
