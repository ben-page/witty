//! The Overview's toolbar drawn in windows of many widths: each control fits
//! the width kept for it and stays inside the sheet, only the window's width
//! moves one, and Close and the Show menu take their clicks in a narrow window.

use egui::{
    Event, FullOutput, Id, Key, LayerId, Modifiers, Order, Pos2, Rect, Shape, ViewportCommand,
    ViewportId,
};
use witty_protocol::{AttachTo, ClientMsg, OverviewRequest, StatusView};

use super::ClientApp;
use super::empty_window::EmptyWindow;
use super::overview_look_tests::styled;
use super::overview_tests::{with_overview, with_two_cards, witty_view};
use super::test_support::{FrameIn, button_in, shapes, window};
use crate::overview::toolbar::CLEAR_H;
use crate::overview::toolbar_layout::{CLOSE_W, GROUP_W, SHOW_W};
use crate::overview::{GroupBy, StateFilter, frame};
use crate::test_events::{press, press_with, primary, text as typed};

/// Show's choices, as the toolbar names them.
const FILTERS: [(StateFilter, &str); 7] = [
    (StateFilter::All, "All"),
    (StateFilter::Only(StatusView::NeedsYou), "Needs you"),
    (StateFilter::Only(StatusView::Failed), "Failed"),
    (StateFilter::Only(StatusView::Done), "Done"),
    (StateFilter::Only(StatusView::Working), "Working"),
    (StateFilter::Only(StatusView::GoneQuiet), "Gone quiet"),
    (StateFilter::Only(StatusView::NewOutput), "New output"),
];

/// `app` in a window's fonts and style: the widths are those of a window.
pub(super) fn dressed(app: ClientApp) -> ClientApp {
    crate::chrome::install_fonts(&app.ctx);
    styled(app)
}

/// A window with no workspace, its Overview open on the same terminals as
/// [`with_overview`]'s.
fn without_workspace() -> ClientApp {
    let view = witty_view(&with_overview());
    let mut app = ClientApp::for_test();
    app.settle();
    app.empty = EmptyWindow::new(&AttachTo::Overview);
    app.open_overview(OverviewRequest::Show);
    app.overview_view(view);
    app.refresh_overview();
    app
}

/// A window with a workspace and one without.
const WINDOWS: [(bool, fn() -> ClientApp); 2] =
    [(true, with_two_cards), (false, without_workspace)];

/// Draws `app` in a window of `screen` until it is settled there, past the
/// Overview's fade in.
pub(super) fn settled_in(app: &mut ClientApp, screen: Rect) -> FullOutput {
    for _ in 0..3 {
        app.frame(FrameIn::idle().screen(screen).after(0.1));
    }
    app.frame(FrameIn::idle().screen(screen).after(0.1))
}

/// The overlay's layout in `app`'s window of `screen`, after a frame there.
pub(super) fn layout(app: &ClientApp, screen: Rect) -> frame::OverlayRects {
    frame::layout(screen, app.mirror.area(), app.has_workspace())
}

/// The text drawn in `area` that `wanted` takes, and its rect.
fn text_where(out: &FullOutput, area: Rect, wanted: impl Fn(&str) -> bool) -> Option<(&str, Rect)> {
    shapes(out).into_iter().find_map(|s| match s {
        Shape::Text(t) if wanted(t.galley.text()) => {
            let r = t.galley.rect.translate(t.pos.to_vec2());
            area.intersects(r).then(|| (t.galley.text(), r))
        }
        _ => None,
    })
}

/// Where the toolbar's controls were drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    search: Rect,
    close: Rect,
    /// The tab control, its trough around all four segments.
    group: Rect,
    segments: [Rect; 4],
    show: Option<Rect>,
}

impl Drawn {
    /// The controls `out` drew around `toolbar`.
    fn of(app: &ClientApp, out: &FullOutput, toolbar: Rect) -> Self {
        // Wider than the window and three rows high, so a control that left
        // the toolbar is found; under the menu bar, which has a Workspace too.
        let top = toolbar.top() - 8.0;
        let near = toolbar
            .expand2(egui::vec2(1000.0, 0.0))
            .with_min_y(top)
            .with_max_y(top + 128.0);
        let segments =
            ["Activity", "Workspaces", "Messages", "Manage"].map(|name| button_in(out, name, near));
        let both = segments[0].union(segments[3]);
        let (group, boxes): (Vec<Rect>, Vec<Rect>) = shapes(out)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Rect(r) if r.fill == app.chrome.field && near.contains_rect(r.rect) => {
                    Some(r.rect)
                }
                _ => None,
            })
            .partition(|r| r.contains_rect(both));
        // In a small window other fields show beside the sheet.
        let close = button_in(out, "Close", near);
        let search_at = crate::overview::toolbar_layout::parts(toolbar)
            .search
            .center();
        let boxes: Vec<_> = boxes
            .into_iter()
            .filter(|r| r.contains(search_at))
            .collect();
        let ([group], [search]) = (&group[..], &boxes[..]) else {
            panic!("one trough and one search box: {group:?} {boxes:?}");
        };
        Self {
            search: *search,
            close,
            group: *group,
            segments,
            show: text_where(out, near, |t| t.starts_with("Show: "))
                .map(|(label, _)| button_in(out, label, near)),
        }
    }

    /// Every control drawn.
    fn all(&self) -> Vec<Rect> {
        [self.search, self.close, self.group]
            .into_iter()
            .chain(self.segments)
            .chain(self.show)
            .collect()
    }
}

/// A primary click at `at` in a window of `screen`: the press in one frame,
/// the release in the next. Returns what the release's frame drew.
fn click(app: &mut ClientApp, screen: Rect, at: Pos2) -> FullOutput {
    let down = vec![Event::PointerMoved(at), primary(at, true)];
    app.frame(FrameIn::new(down).screen(screen).after(0.1));
    app.frame(
        FrameIn::new(vec![primary(at, false)])
            .screen(screen)
            .after(0.1),
    )
}

#[test]
fn each_toolbar_control_fits_the_width_kept_for_it() {
    let mut app = dressed(with_two_cards());
    let screen = window(1200.0, 800.0);
    let fits = |name: &str, drawn: f32, kept: f32| {
        assert!(
            (kept - 4.0..=kept + 0.01).contains(&drawn),
            "{name} is {drawn} wide, {kept} kept"
        );
    };
    let mut longest: f32 = 0.0;
    for (filter, name) in FILTERS {
        app.overview.as_mut().expect("open").set_filter(filter);
        let out = settled_in(&mut app, screen);
        let toolbar = layout(&app, screen).toolbar;
        let drawn = Drawn::of(&app, &out, toolbar);
        fits("Close", drawn.close.width(), CLOSE_W);
        fits("the tabs", drawn.group.width(), GROUP_W);
        let show = drawn.show.expect("drawn");
        fits(name, show.width(), SHOW_W);
        // What the button would be without its least width: egui's gap
        // between its words and its arrow is twice the icon spacing.
        let label = format!("Show: {name}");
        let (_, words) = text_where(&out, show, |t| t == label).expect("the words");
        let (_, arrow) = text_where(&out, show, |t| t == "\u{25be}").expect("the arrow");
        assert!(
            (words.left() - show.left() - 10.0).abs() < 0.1,
            "{name}: {words:?}"
        );
        let gap = 2.0 * app.ctx.global_style().spacing.icon_spacing;
        longest = longest.max(show.width() - (arrow.left() - words.right() - gap));
    }
    fits("Show's longest label", longest, SHOW_W);
}

#[test]
fn clear_all_is_as_high_as_the_room_it_asks_for() {
    let mut app = dressed(with_two_cards());
    let screen = window(1200.0, 800.0);
    let out = settled_in(&mut app, screen);
    let footer = layout(&app, screen).footer;
    let drawn = button_in(&out, "Clear all", footer).height();
    assert!((drawn - CLEAR_H).abs() < 0.01, "{drawn} high");
}

/// The id of the widget `app`'s last frame had at `at` that takes clicks: the
/// last one added there.
fn id_at(app: &ClientApp, at: Pos2) -> Id {
    app.ctx.viewport(|v| {
        let overview = LayerId::new(Order::Middle, Id::unique("witty-overview"));
        v.prev_pass
            .widgets
            .get_layer(overview)
            .filter(|w| w.sense.senses_click() && w.rect.contains(at))
            .last()
            .expect("a widget")
            .id
    })
}

#[test]
fn no_widget_changes_its_id_with_the_toolbar() {
    let mut app = dressed(with_two_cards());
    let mut ids = Vec::new();
    for w in [1200.0, 500.0] {
        let screen = window(w, 800.0);
        for group in [GroupBy::Workspace, GroupBy::Status] {
            app.overview.as_mut().expect("open").set_group(group);
            let out = settled_in(&mut app, screen);
            let r = layout(&app, screen);
            let drawn = Drawn::of(&app, &out, r.toolbar);
            let clear = button_in(&out, "Clear all", r.footer).center();
            let same = [
                drawn.close.center(),
                drawn.search.center(),
                drawn.segments[0].center(),
                drawn.segments[1].center(),
                drawn.segments[2].center(),
                drawn.segments[3].center(),
                r.list.center_top() + egui::vec2(0.0, 12.0),
                clear,
            ];
            let show = drawn.show.map(|s| id_at(&app, s.center()));
            ids.push((w, group, same.map(|at| id_at(&app, at)), show));
        }
    }
    let (_, _, first, show) = &ids[0];
    for (w, group, same, its_show) in &ids {
        assert_eq!(same, first, "{w} wide, {group:?}");
        if its_show.is_some() {
            assert_eq!(its_show, show, "{w} wide, {group:?}");
        }
    }
    assert_eq!(ids.iter().filter(|i| i.3.is_some()).count(), 2);
}

#[test]
fn the_four_tabs_fit_and_never_overlap() {
    // Each pair is either side of a width where the arrangement changes.
    let widths = [
        1280.0, 1200.0, 1014.0, 1013.0, 900.0, 811.0, 810.0, 800.0, 562.0, 561.0, 464.0, 463.0,
        462.0, 460.0, 449.0, 448.0, 370.0, 369.0, 368.0, 367.0, 320.0, 296.0, 295.0, 250.0, 240.0,
    ];
    for (has_workspace, open) in WINDOWS {
        let mut app = dressed(open());
        let ov = app.overview.as_mut().expect("open");
        ov.set_filter(StateFilter::Only(StatusView::NewOutput));
        for group in [GroupBy::Workspace, GroupBy::Status] {
            app.overview.as_mut().expect("open").set_group(group);
            for w in widths {
                let screen = window(w, 800.0);
                let out = settled_in(&mut app, screen);
                assert_eq!(app.has_workspace(), has_workspace);
                let r = layout(&app, screen);
                let drawn = Drawn::of(&app, &out, r.toolbar);
                let case = format!("{w} wide, {group:?}, workspace: {has_workspace}");
                assert_eq!(drawn.show.is_some(), group == GroupBy::Workspace, "{case}");
                let area = if w >= 250.0 { r.toolbar } else { r.sheet };
                for control in drawn.all() {
                    assert!(
                        area.expand(0.1).contains_rect(control),
                        "{case}: {control:?} leaves {area:?}: {drawn:?}"
                    );
                }
                let apart = [
                    Some(drawn.search),
                    Some(drawn.close),
                    Some(drawn.group),
                    drawn.show,
                ];
                let apart: Vec<Rect> = apart.into_iter().flatten().collect();
                for (i, a) in apart.iter().enumerate() {
                    assert!(
                        apart[i + 1..].iter().all(|b| !a.intersects(*b)),
                        "{case}: {drawn:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_tab_control_has_an_accessible_name() {
    let mut app = dressed(with_two_cards());
    app.ctx.enable_accesskit();
    for (w, named) in [(1200.0, 1), (500.0, 1)] {
        let out = settled_in(&mut app, window(w, 800.0));
        let nodes = out
            .platform_output
            .accesskit_update
            .expect("the nodes")
            .nodes;
        let groups = nodes
            .iter()
            .filter(|(_, n)| n.role() == egui::accesskit::Role::Group)
            .filter(|(_, n)| n.label() == Some("Overview tabs"))
            .count();
        assert_eq!(groups, named, "{w} wide");
    }
}

/// Where what is under the toolbar starts, as `out` drew it: the middle of the
/// preview's heading where the window has room for one, and the top of the
/// first row when the list has one.
fn under_the_toolbar(out: &FullOutput, r: &frame::OverlayRects) -> (Option<f32>, Option<f32>) {
    let heading = shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) => Some(t.galley.rect.translate(t.pos.to_vec2())),
            _ => None,
        })
        .filter(|t| {
            (t.left() - r.preview.left()).abs() < 0.1 && r.sheet.y_range().contains(t.top())
        })
        .map(|t| t.center().y)
        .min_by(f32::total_cmp);
    // Each row is clipped to its own rect.
    let first_row = out
        .shapes
        .iter()
        .map(|s| s.clip_rect)
        .filter(|c| c.x_range() == r.list.x_range() && c.top() > r.sheet.top())
        .map(|c| c.top())
        .min_by(f32::total_cmp);
    (heading, first_row)
}

#[test]
fn nothing_in_the_toolbar_moves_on_a_key() {
    for w in [1200.0, 800.0, 400.0] {
        let screen = window(w, 800.0);
        let mut app = dressed(with_two_cards());
        let first = settled_in(&mut app, screen);
        let r = layout(&app, screen);
        let before = Drawn::of(&app, &first, r.toolbar);
        let (heading, first_row) = under_the_toolbar(&first, &r);
        assert!(first_row.is_some(), "{w}: rows are listed");
        assert_eq!(heading.is_some(), w > 400.0, "{w}: the preview's heading");
        // `events` in one frame, then a frame without any: nothing has moved
        // after either.
        let mut step = |what: &str, events: Vec<Event>| {
            for events in [events, Vec::new()] {
                let out = app.frame(FrameIn::new(events).screen(screen).after(0.1));
                let now = Drawn::of(&app, &out, r.toolbar);
                let group = app.overview.as_ref().expect("open").list_options().group;
                let shown = group == GroupBy::Workspace;
                assert_eq!(now.show.is_some(), shown, "{w}: {what}");
                let show = now.show.or(before.show);
                assert_eq!(Drawn { show, ..now }, before, "{w}: {what}");
                let (h, row) = under_the_toolbar(&out, &r);
                let row = row.or(first_row);
                assert_eq!((h, row), (heading, first_row), "{w}: {what}");
            }
            app.overview.as_ref().expect("open").list_options()
        };
        step("to the box", vec![press_with(Key::F, Modifiers::CTRL)]);
        let now = step("typed", (0..60).map(|_| typed("w")).collect());
        assert_eq!(now.query.len(), 60, "{w}");
        // The clipboard's answer comes two frames after it was asked for.
        let paste = press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT);
        step("a paste asked for", vec![paste]);
        let now = step("pasted", vec![Event::Paste("m".repeat(5000))]);
        let pasted = now.query.len();
        assert!(pasted > 60, "{w}: {pasted}");
        let now = step("Backspace", vec![press(Key::Backspace)]);
        assert_eq!(now.query.len(), pasted - 1, "{w}");
        step("Escape clears the search", vec![press(Key::Escape)]);
        step("Tab to Show", vec![press(Key::Tab)]);
        for (filter, name) in FILTERS.into_iter().cycle().skip(1).take(FILTERS.len()) {
            let now = step(name, vec![press(Key::ArrowRight)]);
            assert_eq!(now.filter, filter, "{w}");
        }
        step("to the tabs", vec![press(Key::Tab)]);
        for group in [GroupBy::Status, GroupBy::Workspace] {
            let now = step("Space", vec![press(Key::Space)]);
            assert_eq!(now.group, group, "{w}");
        }
    }
}

#[test]
fn a_click_on_close_closes_the_overview() {
    for w in [1200.0, 400.0] {
        let screen = window(w, 800.0);
        for (has_workspace, open) in WINDOWS {
            let case = format!("{w} wide, workspace: {has_workspace}");
            let mut app = dressed(open());
            let out = settled_in(&mut app, screen);
            let toolbar = layout(&app, screen).toolbar;
            let close = Drawn::of(&app, &out, toolbar).close;
            app.take_sent();
            let out = click(&mut app, screen, close.center());
            if has_workspace {
                assert!(app.overview.is_none(), "{case}: still open");
                let off = ClientMsg::SubscribeOverview { on: false };
                let sent = app.take_sent();
                assert!(sent.contains(&off), "{case}: {sent:?}");
            } else {
                let commands = &out.viewport_output[&ViewportId::ROOT].commands;
                let closes = commands.contains(&ViewportCommand::Close);
                assert!(closes, "{case}: {commands:?}");
            }
        }
    }
}

/// Clicks Show at `at` and returns what is drawn once its menu is open.
fn open_show(app: &mut ClientApp, screen: Rect, at: Pos2) -> FullOutput {
    click(app, screen, at);
    assert!(egui::Popup::is_any_open(&app.ctx), "Show opens its menu");
    settled_in(app, screen)
}

#[test]
fn the_show_menu_opens_inside_a_narrow_window() {
    let screen = window(400.0, 800.0);
    let mut app = dressed(with_two_cards());
    let out = settled_in(&mut app, screen);
    let toolbar = layout(&app, screen).toolbar;
    let show = Drawn::of(&app, &out, toolbar).show.expect("drawn");
    let out = open_show(&mut app, screen, show.center());
    let mut failed = None;
    for (filter, name) in FILTERS {
        // An entry is its name and its count.
        let entry = format!("{name}  ");
        let everywhere = screen.expand(1000.0);
        let (_, at) = text_where(&out, everywhere, |t| t.starts_with(&entry))
            .unwrap_or_else(|| panic!("{name} is in the menu"));
        assert!(screen.contains_rect(at), "{name} is at {at:?}");
        if filter == StateFilter::Only(StatusView::Failed) {
            failed = Some(at.center());
        }
    }
    click(&mut app, screen, failed.expect("an entry"));
    let ov = app.overview.as_ref().expect("open");
    let now = ov.list_options().filter;
    assert_eq!(now, StateFilter::Only(StatusView::Failed));
}

#[test]
fn a_short_window_draws_nothing_over_the_toolbar() {
    // The smallest window: three rows of controls leave the list no height.
    let screen = window(240.0, 160.0);
    let mut app = dressed(with_two_cards());
    let out = settled_in(&mut app, screen);
    let r = layout(&app, screen);
    let drawn = Drawn::of(&app, &out, r.toolbar);
    for control in drawn.all() {
        assert!(
            r.sheet.contains_rect(control),
            "{control:?} in {:?}",
            r.sheet
        );
    }
    let clear = text_where(&out, screen, |t| t == "Clear all");
    assert_eq!(clear, None, "no room for Clear all");
    let show = drawn.show.expect("drawn");
    let before = app.overview.as_ref().expect("open").selected_row().cloned();
    open_show(
        &mut app,
        screen,
        show.center_bottom() - egui::vec2(0.0, 2.0),
    );
    let after = app.overview.as_ref().expect("open").selected_row().cloned();
    assert_eq!(after, before, "the click took a row");

    // With no workspace there is less height still: it draws all the same.
    let mut app = dressed(without_workspace());
    settled_in(&mut app, screen);
    assert!(app.overview.is_some());
}

#[test]
fn manage_shares_the_overview_sheet_and_returns_to_activity() {
    let screen = window(1200., 800.);
    let mut app = dressed(with_two_cards());
    let out = settled_in(&mut app, screen);
    let r = layout(&app, screen);
    let tabs = Drawn::of(&app, &out, r.toolbar);
    assert!(tabs.group.right() < tabs.search.left());
    click(&mut app, screen, tabs.segments[3].center());
    let managed = settled_in(&mut app, screen);
    super::test_support::text(&managed, "Add workspace…");
    assert!(text_where(&managed, r.toolbar, |t| t == "Search terminals").is_none());
    let activity = button_in(&managed, "Activity", r.toolbar);
    assert_eq!(activity, tabs.segments[0]);
    click(&mut app, screen, activity.center());
    let out = settled_in(&mut app, screen);
    assert_eq!(
        app.overview.as_ref().unwrap().list_options().group,
        GroupBy::Status
    );
    assert!(Drawn::of(&app, &out, r.toolbar).show.is_none());
}

#[test]
fn switching_views_from_manage_keeps_the_terminal_query_and_the_overview_chord_closes_it() {
    let screen = window(1200., 800.);
    let mut app = dressed(with_two_cards());
    let shortcut = |key| vec![press_with(key, Modifiers::CTRL | Modifiers::SHIFT)];
    app.frame(vec![press_with(Key::F, Modifiers::CTRL)]);
    app.frame(vec![typed("abc")]);
    assert_eq!(app.overview.as_ref().unwrap().list_options().query, "abc");
    app.frame(shortcut(Key::E));
    let out = settled_in(&mut app, screen);
    let toolbar = layout(&app, screen).toolbar;
    let filter = super::test_support::text(&out, "Filter by name or path").1;
    assert!(toolbar.contains_rect(filter));
    click(
        &mut app,
        screen,
        button_in(&out, "Workspaces", toolbar).center(),
    );
    settled_in(&mut app, screen);
    let options = app.overview.as_ref().unwrap().list_options();
    assert_eq!(options.query, "abc");
    assert_eq!(options.group, GroupBy::Workspace);
    app.frame(shortcut(Key::E));
    settled_in(&mut app, screen);
    app.frame(shortcut(Key::O));
    assert!(!app.dialog.is_open());
    assert!(app.overview.is_none());
}

#[test]
fn manage_filter_and_close_never_overlap() {
    let mut app = dressed(with_two_cards());
    app.run(crate::command::Command::WorkspaceManager);
    for width in [240., 320., 400., 480., 640., 1200.] {
        let screen = window(width, 800.);
        let out = settled_in(&mut app, screen);
        let r = layout(&app, screen);
        let close = button_in(&out, "Close", r.toolbar);
        let hidden = super::test_support::text(&out, "Show hidden").1;
        assert!(
            r.toolbar.contains_rect(hidden) && !hidden.intersects(close),
            "{width}: {hidden:?} vs {close:?}"
        );
    }
}
