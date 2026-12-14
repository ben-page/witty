//! Where the workspace switcher's list opens in a window's tab bar: below
//! the bar from one at the top, above it from one at the bottom (over
//! neither the tabs nor a bottom menu bar), its left edge on the button's,
//! at least as wide as the button and as its widest row, and a long list
//! kept on screen and above the bar, in a short window too.

use egui::{Event, FullOutput, Rect};
use jetty_config::{MenuPosition, TabPosition, WindowMode};
use jetty_protocol::WorkspaceId;

use super::ClientApp;
use super::tab_bar_tests::two_tabs;
use super::test_support::{AREA, FrameIn, text, window};
use crate::command::SwitcherEntry;
use crate::test_events::click_at;

/// A window for a switcher test: two tabs, switcher mode, the bars where
/// they are put, `screen` big, and the switcher's workspaces.
struct Setup {
    tabs: TabPosition,
    menus: MenuPosition,
    screen: Rect,
    /// The name of the workspace this window shows.
    here: &'static str,
    /// The names of the other workspaces, in the switcher's order.
    others: Vec<String>,
}

impl Setup {
    /// The test app's window with the tab bar at `tabs`, the menu bar at
    /// `menus`, workspace "main" here and `others` more ("ws 1", ...).
    fn new(tabs: TabPosition, menus: MenuPosition, others: u64) -> Self {
        Self {
            tabs,
            menus,
            screen: AREA,
            here: "main",
            others: (1..=others).map(|n| format!("ws {n}")).collect(),
        }
    }

    /// Settles the window, clicks the switcher open and lets egui size and
    /// place its list.
    fn open(&self) -> Opened {
        let mut app = two_tabs();
        app.ctx.enable_accesskit();
        let settings = app.settings.get_mut();
        settings.tabs.position = self.tabs;
        settings.menus.position = self.menus;
        settings.workspaces.window_mode = WindowMode::Switcher;
        let mut ws = app.mirror.workspace().cloned().expect("a workspace");
        ws.name = jetty_protocol::WireName::cut(self.here);
        let here = ws.id;
        app.show(ws);
        let entry = |id: WorkspaceId, name: &str| SwitcherEntry {
            id,
            here: id == here,
            name: name.to_owned(),
            elsewhere: false,
        };
        app.workspaces.switcher = std::iter::once(entry(here, self.here))
            .chain(
                (1u64..)
                    .zip(&self.others)
                    .map(|(n, name)| entry(WorkspaceId::from(100 + n), name)),
            )
            .collect();
        let screen = self.screen;
        let frame = |app: &mut ClientApp, events: Vec<Event>| {
            app.frame(FrameIn::new(events).screen(screen))
        };
        let mut out = frame(&mut app, Vec::new());
        for _ in 0..3 {
            out = frame(&mut app, Vec::new());
        }
        let button = combo_box_rect(&out);
        let file = text(&out, "File").1;
        let at = button.center();
        frame(&mut app, vec![Event::PointerMoved(at)]);
        frame(&mut app, click_at(at));
        for _ in 0..4 {
            out = frame(&mut app, Vec::new());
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
        Opened {
            list: open[0],
            button,
            file,
            out,
            app,
        }
    }
}

/// A window with the switcher's list open.
struct Opened {
    app: ClientApp,
    /// The list's rect.
    list: Rect,
    /// The switcher's button, as it reported itself to assistive
    /// technology.
    button: Rect,
    /// Where the menu bar's File title is.
    file: Rect,
    /// The last frame's output, the list drawn.
    out: FullOutput,
}

impl Opened {
    /// Asserts the list covers none of the window's tabs.
    fn assert_clear_of_the_tabs(&self) {
        let tabs = self.app.windows.tab_rects();
        assert_eq!(tabs.len(), 2, "the tabs are drawn");
        for t in tabs {
            assert!(
                !self.list.intersects(*t),
                "the list {:?} covers the tab {t:?}",
                self.list
            );
        }
    }

    /// Asserts the list starts on the button's left edge.
    fn assert_on_the_button_s_left_edge(&self) {
        assert!(
            (self.list.left() - self.button.left()).abs() <= 1.0,
            "the list {:?} does not start on the button's left edge {:?}",
            self.list,
            self.button
        );
    }

    /// Asserts the list, opened from a bottom tab bar, lies between the
    /// window's top and the bar's top, its bottom on the bar's.
    fn assert_on_the_bottom_bar(&self) {
        let window = self.app.ctx.content_rect();
        assert!(
            window.contains_rect(self.list),
            "the list {:?} is outside the window {window:?}",
            self.list
        );
        // The tab bar is the first strip below the panes: its top is their
        // bottom.
        let bar_top = self.app.mirror.area().bottom();
        assert!(
            (self.list.bottom() - bar_top).abs() <= 0.5,
            "the list {:?} does not end on the tab bar's top {bar_top}",
            self.list
        );
    }
}

/// The rect of the one widget the frame `out` named a combo box.
fn combo_box_rect(out: &FullOutput) -> Rect {
    let combos: Vec<Rect> = out
        .platform_output
        .accesskit_update
        .iter()
        .flat_map(|u| &u.nodes)
        .filter(|(_, n)| n.role() == egui::accesskit::Role::ComboBox)
        .filter_map(|(_, n)| n.bounds())
        .map(|b| {
            #[allow(clippy::cast_possible_truncation)] // test: points fit an f32
            Rect::from_min_max(
                egui::pos2(b.x0 as f32, b.y0 as f32),
                egui::pos2(b.x1 as f32, b.y1 as f32),
            )
        })
        .collect();
    assert_eq!(combos.len(), 1, "one combo box: {combos:?}");
    combos[0]
}

#[test]
fn from_a_top_tab_bar_the_list_opens_below_the_bar() {
    let open = Setup::new(TabPosition::Top, MenuPosition::Top, 2).open();
    // The tab bar is the last strip above the panes: its bottom is theirs.
    let bar_bottom = open.app.mirror.area().top();
    assert!(
        (open.list.top() - bar_bottom).abs() <= 0.5,
        "the list {:?} does not start on the tab bar's bottom {bar_bottom}",
        open.list
    );
    open.assert_clear_of_the_tabs();
    open.assert_on_the_button_s_left_edge();
}

#[test]
fn from_a_bottom_tab_bar_the_list_opens_above_the_bar() {
    let open = Setup::new(TabPosition::Bottom, MenuPosition::Bottom, 2).open();
    open.assert_on_the_bottom_bar();
    open.assert_clear_of_the_tabs();
    open.assert_on_the_button_s_left_edge();
    assert!(
        !open.list.intersects(open.file),
        "the list {:?} covers the menu bar's File {:?}",
        open.list,
        open.file
    );
}

#[test]
fn a_long_list_from_a_bottom_tab_bar_stays_on_screen_above_the_bar() {
    let open = Setup::new(TabPosition::Bottom, MenuPosition::Bottom, 60).open();
    open.assert_on_the_bottom_bar();
    open.assert_clear_of_the_tabs();
}

#[test]
fn in_a_short_window_a_long_list_fits_the_room_above_a_bottom_tab_bar() {
    // 200 points tall: less room above the bar than the list's height cap.
    // 120: less than egui's least scrolled height (64) besides.
    for height in [200.0, 120.0] {
        let mut setup = Setup::new(TabPosition::Bottom, MenuPosition::Bottom, 20);
        setup.screen = window(1200.0, height);
        let open = setup.open();
        open.assert_on_the_bottom_bar();
        open.assert_clear_of_the_tabs();
    }
}

#[test]
fn the_list_is_as_wide_as_the_button_and_its_widest_row() {
    // A long name here: its button is wider than any row. A long name
    // elsewhere: that row is wider than the button.
    let long = "a workspace with a long name";
    for (here, others) in [
        (long, vec!["ws 1".to_owned()]),
        ("main", vec![long.to_owned()]),
    ] {
        let mut setup = Setup::new(TabPosition::Top, MenuPosition::Top, 0);
        setup.here = here;
        setup.others = others;
        let open = setup.open();
        assert!(
            open.list.width() >= open.button.width() - 0.5,
            "{here}: the list {:?} is narrower than the button {:?}",
            open.list,
            open.button
        );
        // The row's text: the first one drawn is the button's when it is
        // here, so take the one inside the list.
        let row = super::test_support::shapes(&open.out)
            .into_iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == long => {
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    open.list.intersects(r).then_some((t.galley.rows.len(), r))
                }
                _ => None,
            });
        let Some((lines, row)) = row else {
            panic!(
                "{here}: the row {long:?} is drawn in the list {:?}",
                open.list
            );
        };
        assert_eq!(lines, 1, "{here}: the row {long:?} is on one line");
        assert!(
            open.list.contains_rect(row),
            "{here}: the row {row:?} runs out of the list {:?}",
            open.list
        );
    }
}
