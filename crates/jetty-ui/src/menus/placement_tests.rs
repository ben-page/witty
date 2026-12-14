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
