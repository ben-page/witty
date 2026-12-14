//! Where the workspace picker's list opens in a window's tab bar: directly
//! under the picker from a bar at the top, over wrapped rows of tabs too,
//! and directly above it from one at the bottom (over no bottom menu bar),
//! in both tab styles; its left edge on the picker's, at least as wide as
//! the picker and as its widest row, and a long list kept on screen, in a
//! short window too.

use egui::{Event, FullOutput, Rect};
use jetty_config::{MenuPosition, TabPosition, TabStyle, WindowMode};
use jetty_protocol::WorkspaceId;

use super::ClientApp;
use super::tab_bar_tests::with_tabs;
use super::test_support::{AREA, FrameIn, text, window};
use crate::command::SwitcherEntry;
use crate::test_events::click_at;

/// The most a list may open from the picker's edge, in points: a small gap.
const NEAR: f32 = 6.0;

/// A window for a switcher test: its tabs, switcher mode, the bars where
/// they are put, `screen` big, and the switcher's workspaces.
struct Setup {
    tabs: TabPosition,
    menus: MenuPosition,
    /// How many tabs the window shows (two unless set).
    count: u64,
    /// The tab style (Wrap unless set).
    style: TabStyle,
    /// Whether the rows are scrolled down (by the wheel over the picker,
    /// the wheel scrolling) before the switcher is clicked (not unless set).
    scrolled: bool,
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
            count: 2,
            style: TabStyle::Wrap,
            scrolled: false,
            screen: AREA,
            here: "main",
            others: (1..=others).map(|n| format!("ws {n}")).collect(),
        }
    }

    /// Settles the window, clicks the switcher open and lets egui size and
    /// place its list.
    fn open(&self) -> Opened {
        let list: Vec<(u64, u64)> = (1..=self.count).map(|n| (n, n)).collect();
        let mut app = with_tabs(&list);
        app.ctx.enable_accesskit();
        app.settings.choose_tab_style(self.style);
        let settings = app.settings.get_mut();
        settings.tabs.position = self.tabs;
        settings.menus.position = self.menus;
        settings.workspaces.window_mode = WindowMode::Switcher;
        settings.tabs.wheel_switches = false;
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
        if self.scrolled {
            let first = app.windows.tab_rects()[0];
            frame(&mut app, vec![Event::PointerMoved(button.center())]);
            frame(&mut app, vec![wheel_down()]);
            for _ in 0..30 {
                out = frame(&mut app, Vec::new());
            }
            assert!(
                first.is_positive() && !app.windows.tab_rects()[0].is_positive(),
                "the rows scrolled, for this to mean anything"
            );
            assert_eq!(combo_box_rect(&out), button, "the picker stays put");
        }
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
    /// Asserts the list opens directly under the picker: its top a small
    /// gap below the picker's bottom, its left edge on the picker's, inside
    /// the window.
    fn assert_under_the_picker(&self, what: &str) {
        let gap = self.list.top() - self.button.bottom();
        assert!(
            (0.0..=NEAR).contains(&gap),
            "{what}: the list {:?} does not open just under the picker {:?}",
            self.list,
            self.button
        );
        self.assert_on_the_picker_s_left_edge(what);
    }

    /// Asserts the list opens directly above the picker: its bottom a
    /// small gap above the picker's top, its left edge on the picker's,
    /// inside the window.
    fn assert_above_the_picker(&self, what: &str) {
        let gap = self.button.top() - self.list.bottom();
        assert!(
            (0.0..=NEAR).contains(&gap),
            "{what}: the list {:?} does not open just above the picker {:?}",
            self.list,
            self.button
        );
        self.assert_on_the_picker_s_left_edge(what);
    }

    /// Asserts the list starts on the picker's left edge and lies inside
    /// the window.
    fn assert_on_the_picker_s_left_edge(&self, what: &str) {
        assert!(
            (self.list.left() - self.button.left()).abs() <= 1.0,
            "{what}: the list {:?} does not start on the picker's left edge {:?}",
            self.list,
            self.button
        );
        let window = self.app.ctx.content_rect();
        assert!(
            window.contains_rect(self.list),
            "{what}: the list {:?} is outside the window {window:?}",
            self.list
        );
    }
}

/// A wheel turn down, far enough to scroll rows of tabs to their end.
fn wheel_down() -> Event {
    Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -2000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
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
fn from_a_top_tab_bar_the_list_opens_under_the_picker_over_wrapped_rows() {
    for style in [TabStyle::Wrap, TabStyle::Scroll] {
        let mut setup = Setup::new(TabPosition::Top, MenuPosition::Top, 2);
        setup.count = 30;
        setup.style = style;
        let open = setup.open();
        if style == TabStyle::Wrap {
            let under = open
                .app
                .windows
                .tab_rects()
                .iter()
                .filter(|t| t.top() >= open.button.bottom())
                .count();
            assert!(
                under > 0,
                "the tabs must wrap under the picker {:?} for this to mean anything",
                open.button
            );
        }
        open.assert_under_the_picker(&format!("{style:?}"));
    }
}

#[test]
fn with_wrapped_rows_scrolled_a_click_on_the_picker_opens_its_list() {
    let mut setup = Setup::new(TabPosition::Top, MenuPosition::Top, 2);
    setup.count = 120;
    setup.scrolled = true;
    let open = setup.open();
    let under = open
        .app
        .windows
        .tab_rects()
        .iter()
        .any(|t| t.top() < open.button.bottom());
    assert!(
        under,
        "a scrolled row passes under the picker {:?}",
        open.button
    );
    open.assert_under_the_picker("scrolled");
}

#[test]
fn from_a_bottom_tab_bar_the_list_opens_above_the_picker() {
    for style in [TabStyle::Wrap, TabStyle::Scroll] {
        let mut setup = Setup::new(TabPosition::Bottom, MenuPosition::Bottom, 2);
        setup.style = style;
        let open = setup.open();
        open.assert_above_the_picker(&format!("{style:?}"));
        assert!(
            !open.list.intersects(open.file),
            "{style:?}: the list {:?} covers the menu bar's File {:?}",
            open.list,
            open.file
        );
    }
}

#[test]
fn a_long_list_from_a_bottom_tab_bar_stays_on_screen_above_the_picker() {
    let open = Setup::new(TabPosition::Bottom, MenuPosition::Bottom, 60).open();
    open.assert_above_the_picker("60 workspaces");
}

#[test]
fn in_a_short_window_a_long_list_fits_the_room_beside_the_picker() {
    // 200 points tall: less room beside the picker than the list's height
    // cap. 120: less than egui's least scrolled height (64) besides.
    for height in [200.0, 120.0] {
        for tabs in [TabPosition::Top, TabPosition::Bottom] {
            let mut setup = Setup::new(tabs, MenuPosition::Bottom, 20);
            setup.screen = window(1200.0, height);
            let open = setup.open();
            let what = format!("{height} tall, tabs {tabs:?}");
            if tabs == TabPosition::Top {
                open.assert_under_the_picker(&what);
            } else {
                open.assert_above_the_picker(&what);
            }
        }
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
