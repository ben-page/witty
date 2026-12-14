//! Where the workspace switcher's list opens in a window's tab bar: below
//! the bar from one at the top, above it from one at the bottom (over
//! neither the tabs nor a bottom menu bar), and a long list kept on screen
//! and above the bar.

use egui::{Event, Rect};
use jetty_config::{MenuPosition, TabPosition, WindowMode};
use jetty_protocol::WorkspaceId;

use super::ClientApp;
use super::tab_bar_tests::two_tabs;
use super::test_support::{FrameIn, text};
use crate::command::SwitcherEntry;
use crate::test_events::click_at;

/// A settled window of two tabs in switcher mode, showing workspace "main"
/// with `others` more workspaces in the switcher, the tab bar at `tabs` and
/// the menu bar at `menus`, and its last frame's output.
fn switcher_window(
    tabs: TabPosition,
    menus: MenuPosition,
    others: u64,
) -> (ClientApp, egui::FullOutput) {
    let mut app = two_tabs();
    let settings = app.settings.get_mut();
    settings.tabs.position = tabs;
    settings.menus.position = menus;
    settings.workspaces.window_mode = WindowMode::Switcher;
    let mut ws = app.mirror.workspace().cloned().expect("a workspace");
    ws.name = jetty_protocol::WireName::cut("main");
    let here = ws.id;
    app.show(ws);
    let entry = |id: WorkspaceId, name: String| SwitcherEntry {
        id,
        here: id == here,
        name,
        elsewhere: false,
    };
    app.workspaces.switcher = std::iter::once(entry(here, "main".to_owned()))
        .chain((1..=others).map(|n| entry(WorkspaceId::from(100 + n), format!("ws {n}"))))
        .collect();
    let mut out = app.frame(FrameIn::idle());
    for _ in 0..3 {
        out = app.frame(FrameIn::idle());
    }
    (app, out)
}

/// Clicks the switcher (the button showing "main") open, lets egui size
/// and place its list, and returns the list's rect: the one area in front.
fn open_the_list(app: &mut ClientApp, out: &egui::FullOutput) -> Rect {
    let at = text(out, "main").1.center();
    app.frame(FrameIn::new(vec![Event::PointerMoved(at)]));
    app.frame(FrameIn::new(click_at(at)));
    for _ in 0..4 {
        app.frame(FrameIn::idle());
    }
    let open: Vec<Rect> = app.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == egui::Order::Foreground)
            .filter_map(|l| m.area_rect(l.id))
            .collect()
    });
    assert_eq!(open.len(), 1, "the switcher opened one list: {open:?}");
    open[0]
}

/// Asserts `list` covers none of the window's tabs.
fn assert_clear_of_the_tabs(app: &ClientApp, list: Rect) {
    let tabs = app.windows.tab_rects();
    assert_eq!(tabs.len(), 2, "the tabs are drawn");
    for t in tabs {
        assert!(
            !list.intersects(*t),
            "the list {list:?} covers the tab {t:?}"
        );
    }
}

#[test]
fn from_a_top_tab_bar_the_list_opens_below_the_bar() {
    let (mut app, out) = switcher_window(TabPosition::Top, MenuPosition::Top, 2);
    let list = open_the_list(&mut app, &out);
    // The tab bar is the last strip above the panes: its bottom is theirs.
    let bar_bottom = app.mirror.area().top();
    assert!(
        (list.top() - bar_bottom).abs() <= 0.5,
        "the list {list:?} does not start on the tab bar's bottom {bar_bottom}"
    );
    assert_clear_of_the_tabs(&app, list);
    let button = text(&out, "main").1;
    assert!(
        (list.left() - button.left()).abs() <= 12.0 && list.left() <= button.left(),
        "the list {list:?} starts at the switcher's left edge, by {button:?}"
    );
}

#[test]
fn from_a_bottom_tab_bar_the_list_opens_above_the_bar() {
    let (mut app, out) = switcher_window(TabPosition::Bottom, MenuPosition::Bottom, 2);
    let file = text(&out, "File").1;
    let list = open_the_list(&mut app, &out);
    // The tab bar is the first strip below the panes: its top is their
    // bottom.
    let bar_top = app.mirror.area().bottom();
    assert!(
        (list.bottom() - bar_top).abs() <= 0.5,
        "the list {list:?} does not end on the tab bar's top {bar_top}"
    );
    assert_clear_of_the_tabs(&app, list);
    assert!(
        !list.intersects(file),
        "the list {list:?} covers the menu bar's File {file:?}"
    );
}

#[test]
fn a_long_list_from_a_bottom_tab_bar_stays_on_screen_above_the_bar() {
    let (mut app, out) = switcher_window(TabPosition::Bottom, MenuPosition::Bottom, 60);
    let list = open_the_list(&mut app, &out);
    let window = app.ctx.content_rect();
    assert!(
        window.contains_rect(list),
        "the list {list:?} is outside the window {window:?}"
    );
    let bar_top = app.mirror.area().bottom();
    assert!(
        list.bottom() <= bar_top + 0.5,
        "the list {list:?} reaches below the tab bar's top {bar_top}"
    );
    assert_clear_of_the_tabs(&app, list);
}
