//! What a settled frame of the window's chrome allocates, and what it lays out again: whole
//! windows through their own frames, with the chrome's fonts ([`chrome_app`]). An allocation test
//! compares two windows' frames, so it holds whatever egui itself allocates.

use std::sync::{Arc, Weak};

use egui::epaint::TextShape;
use egui::{
    Color32, Event, FullOutput, Galley, Key, Modifiers, PointerButton, Pos2, Rect, Shape, pos2,
};
use jetty_config::TabStyle;
use jetty_platform::conformance::allocations;
use jetty_protocol::{
    BranchView, ContextView, StatusView, TerminalView, WireName, WirePath, WireVec, WorkspaceView,
};

use super::ClientApp;
use super::test_support::{FrameIn, shapes, tabs, term, term_view, text};
use crate::system_fonts::SystemFonts;
use crate::test_events::{button, press};
use crate::test_frame::FindsNothing;

/// The time between two frames (a 60 Hz display).
const STEP: f64 = 1.0 / 60.0;

/// The frames a window runs before a test reads it: egui's own buffers have grown by then.
const SETTLE: usize = 10;

/// What tab `i` is titled: one width for every tab.
fn title(i: u64) -> String {
    format!("tab {i:02}")
}

/// A workspace named `name` of `n` one-terminal tabs, the first active, each terminal working on
/// a branch of a repo.
fn workspace(n: u64, name: &str) -> WorkspaceView {
    let mut ws = tabs(&(1..=n).map(|i| (i, i)).collect::<Vec<_>>(), 0);
    ws.name = WireName::cut(name);
    for (i, tab) in (1..).zip(ws.tabs.iter_mut()) {
        tab.title = WireName::cut(title(i));
        tab.status = StatusView::Working;
    }
    let terminal = |i| {
        let mut context = ContextView::default();
        context.repo = WirePath::new("/repo/.git".to_owned()).expect("fits");
        context.repo_name = WireName::cut("repo");
        context.branch = BranchView::Named(WireName::cut("main"));
        let mut t = TerminalView::default();
        t.id = term(i);
        t.status = StatusView::Working;
        t.context = Some(context);
        t
    };
    ws.terminals = WireVec::cut((1..=n).map(terminal).collect());
    ws
}

/// A window showing [`workspace`]`(n, name)`, with the chrome's fonts and what `setup` changes
/// before its first frame, settled.
fn chrome_app(n: u64, name: &str, setup: impl FnOnce(&mut ClientApp)) -> ClientApp {
    let mut app = ClientApp::for_test();
    crate::chrome::install_fonts(&app.ctx);
    setup(&mut app);
    app.show(workspace(n, name));
    for i in 1..=n {
        app.add_term(term(i), term_view(80, 24, 0, 0));
    }
    for _ in 0..SETTLE {
        step(&mut app, Vec::new());
    }
    app
}

/// One frame, [`STEP`] after the last.
fn step(app: &mut ClientApp, events: Vec<Event>) -> FullOutput {
    app.frame(FrameIn::new(events).after(STEP))
}

/// What one more idle frame of `app` allocates.
fn frame_cost(app: &mut ClientApp) -> u64 {
    allocations(|| step(app, Vec::new())).1
}

/// Where tab `i` (counted from 0) was drawn in the last frame.
fn tab_rect(app: &ClientApp, i: usize) -> Rect {
    app.windows.tab_rects()[i]
}

#[test]
fn a_tab_costs_no_allocation() {
    let cost = |n| {
        // Scroll style: each of Wrap style's rows is an egui `Ui`, which allocates.
        let mut app = chrome_app(n, "api", |app| {
            app.settings.choose_tab_style(TabStyle::Scroll);
        });
        frame_cost(&mut app)
    };
    let (twenty, forty) = (cost(20), cost(40));
    assert_eq!(twenty, forty, "20 tabs, 40 tabs");
}

/// The `×` drawn in `tab`.
fn close_mark(out: &FullOutput, tab: Rect) -> &TextShape {
    let mark = shapes(out).into_iter().find_map(|s| match s {
        Shape::Text(t) if t.galley.text() == "×" && tab.contains(t.pos) => Some(t),
        _ => None,
    });
    mark.expect("every tab has a ×")
}

/// The colour `t` is painted in.
fn ink(t: &TextShape) -> Color32 {
    match t.galley.job.sections[0].format.color {
        Color32::PLACEHOLDER => t.fallback_color,
        own => own,
    }
}

#[test]
fn a_hovered_close_button_is_not_laid_out_again() {
    let mut app = chrome_app(3, "api", |_| {});
    for i in [0, 1] {
        let tab = tab_rect(&app, i);
        let out = step(&mut app, vec![Event::PointerGone]);
        let rest = close_mark(&out, tab);
        assert_ne!(ink(rest), app.chrome.strong, "tab {i} at rest");
        let at = rest.visual_bounding_rect().center();
        step(&mut app, vec![Event::PointerMoved(at)]);
        let out = step(&mut app, Vec::new());
        let hovered = close_mark(&out, tab);
        assert_eq!(ink(hovered), app.chrome.strong, "tab {i} hovered");
        assert!(
            Arc::ptr_eq(&rest.galley, &hovered.galley),
            "tab {i}: the × is laid out again"
        );
    }
}

/// Where the tab menu's first row is, if the menu shows.
fn menu_row(out: &FullOutput) -> Option<Pos2> {
    shapes(out).into_iter().find_map(|s| match s {
        Shape::Text(t) if t.galley.text() == "Close" => Some(t.pos),
        _ => None,
    })
}

/// Presses and releases `with` at `at`, each in its own frame: the release's frame.
fn click(app: &mut ClientApp, at: Pos2, with: PointerButton) -> FullOutput {
    step(app, vec![Event::PointerMoved(at)]);
    step(app, vec![button(at, with, true, Modifiers::NONE)]);
    step(app, vec![button(at, with, false, Modifiers::NONE)])
}

#[test]
fn a_tabs_menu_opens_on_the_click_that_asks_for_it() {
    let mut app = chrome_app(3, "api", |_| {});
    // Each point is above the menu the last one opened, which goes down from its click.
    let on = |app: &ClientApp, i: usize, y: f32| {
        let tab = tab_rect(app, i);
        pos2(tab.center().x, tab.top() + y)
    };
    let mut from_click = None;
    for (i, y) in [(1, 16.0), (2, 11.0), (0, 6.0)] {
        let at = on(&app, i, y);
        click(&mut app, at, PointerButton::Secondary);
        // egui sizes a new menu unseen in the click's frame.
        let row = menu_row(&step(&mut app, Vec::new()));
        let row =
            row.unwrap_or_else(|| panic!("tab {i}'s menu shows in the frame after its click"));
        let offset = row - at;
        assert!(
            (offset - *from_click.get_or_insert(offset)).length() <= 1.0,
            "tab {i}'s menu opens at its click: {offset:?}"
        );
        assert_eq!(menu_row(&step(&mut app, Vec::new())), Some(row), "it stays");
    }
    let at = on(&app, 0, 3.0);
    let out = click(&mut app, at, PointerButton::Primary);
    assert_eq!(menu_row(&out), None, "a click on the tab closes it");
    assert_eq!(menu_row(&step(&mut app, Vec::new())), None);
    click(&mut app, at, PointerButton::Secondary);
    assert!(menu_row(&step(&mut app, Vec::new())).is_some(), "again");
    step(&mut app, vec![press(Key::Escape)]);
    assert_eq!(menu_row(&step(&mut app, Vec::new())), None, "Escape");
}

/// The galley tab `i` (counted from 1) draws its title with.
fn title_galley(out: &FullOutput, i: u64) -> Arc<Galley> {
    text(out, &title(i)).0
}

#[test]
fn a_title_no_longer_drawn_is_dropped() {
    let mut app = chrome_app(2, "api", |_| {});
    let out = step(&mut app, Vec::new());
    let [gone, stays] = [1, 2].map(|i| Arc::downgrade(&title_galley(&out, i)));
    drop(out);
    let mut ws = app.mirror.workspace().cloned().expect("a workspace");
    ws.tabs[0].title = WireName::cut("renamed");
    app.show(ws);
    // egui's own galley cache drops what a pass did not ask for as the next pass begins.
    for _ in 0..2 {
        step(&mut app, Vec::new());
    }
    let kept = |galley: &Weak<Galley>| galley.strong_count() > 0;
    assert!(kept(&stays), "the other tab's title is still drawn");
    assert!(!kept(&gone), "the renamed tab's old title is still kept");
}

/// The system's fonts arriving rebuild egui's atlas in that very frame.
#[test]
fn a_font_provider_gives_its_first_frames_titles_new_glyphs() {
    let mut app = chrome_app(2, "api", |_| {});
    let titles = |out: &FullOutput| [1, 2].map(|i| title_galley(out, i));
    let before = titles(&step(&mut app, Vec::new()));
    let settled = titles(&step(&mut app, Vec::new()));
    for (was, is) in before.iter().zip(&settled) {
        assert!(Arc::ptr_eq(was, is), "{:?} is kept", is.text());
    }
    app.system_fonts = SystemFonts::ready_with(Arc::new(FindsNothing));
    let arrived = titles(&step(&mut app, Vec::new()));
    assert!(!app.system_fonts.pending(), "the frame installed it");
    for (was, is) in settled.iter().zip(&arrived) {
        assert!(
            !Arc::ptr_eq(was, is),
            "{:?} is drawn with the old atlas's glyphs",
            is.text()
        );
    }
}
