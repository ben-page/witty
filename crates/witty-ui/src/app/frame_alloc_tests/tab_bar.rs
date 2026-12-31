//! The tab bar: its tabs, their close buttons and their context menus, and what they do when the
//! system's fonts arrive.

use std::sync::{Arc, Weak};

use egui::epaint::TextShape;
use egui::{Event, FullOutput, Galley, Key, PointerButton, Pos2, Rect, Shape, pos2};
use witty_config::TabStyle;
use witty_protocol::{WireName, WirePath};

use super::{chrome_app, click, frame_cost, settle, step, text_at, title, workspace};
use crate::app::ClientApp;
use crate::app::test_support::{shapes, text};
use crate::system_fonts::SystemFonts;
use crate::test_events::press;
use crate::test_frame::{FOREIGN, FindsNothing, HasForeign, ink, isolated};

/// Where tab `i` (counted from 0) was drawn in the last frame.
fn tab_rect(app: &ClientApp, i: usize) -> Rect {
    app.windows.tab_rects()[i]
}

#[test]
fn a_tab_costs_no_allocation() {
    isolated(|| {
        let cost = |n| {
            // Scroll style: each of Wrap style's rows is an egui `Ui`, which allocates.
            let mut app = chrome_app(n, "api", |app| {
                app.settings.choose_tab_style(TabStyle::Scroll);
            });
            let shared = frame_cost(&mut app);
            // One clone per tab: computing their distinguishing labels belongs to the view change.
            let mut ws = workspace(n, "api");
            for (i, terminal) in ws.terminals.iter_mut().enumerate() {
                terminal.context.as_mut().unwrap().repo =
                    WirePath::new(format!("/{i}/repo/.git")).unwrap();
            }
            app.show(ws);
            settle(&mut app);
            assert_eq!(frame_cost(&mut app), shared, "{n} clones");
            shared
        };
        let (twenty, forty) = (cost(20), cost(40));
        assert_eq!(twenty, forty, "20 tabs, 40 tabs");
    });
}

/// The `×` drawn in `tab`.
fn close_mark(out: &FullOutput, tab: Rect) -> &TextShape {
    let mark = shapes(out).into_iter().find_map(|s| match s {
        Shape::Text(t) if t.galley.text() == "×" && tab.contains(t.pos) => Some(t),
        _ => None,
    });
    mark.expect("every tab has a ×")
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
    text_at(out, "Close")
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

/// A title's width and cut are measured in the fonts: one measured before the system's arrived is
/// measured again in the frame that draws it with them.
#[test]
fn a_font_provider_gives_its_first_frame_tabs_new_widths() {
    let window = |fonts| chrome_app(3, "api", |app| app.system_fonts = fonts);
    let show = |app: &mut ClientApp| {
        let mut ws = app.mirror.workspace().cloned().expect("a workspace");
        ws.tabs[0].title = WireName::cut(FOREIGN.repeat(5));
        ws.tabs[1].title = WireName::cut(FOREIGN.repeat(80));
        app.show(ws);
    };
    let drawn = |app: &mut ClientApp| {
        let out = step(app, Vec::new());
        let titles: Vec<String> = shapes(&out)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Text(t) if t.galley.text().starts_with(FOREIGN) => {
                    Some(t.galley.text().to_owned())
                }
                _ => None,
            })
            .collect();
        assert_eq!(titles.len(), 2, "{titles:?}");
        assert!(titles[1].ends_with('\u{2026}'), "cut: {titles:?}");
        (app.windows.tab_rects().to_vec(), titles)
    };
    let provider = || SystemFonts::ready_with(Arc::new(HasForeign { scale: 1.0 }));

    let mut app = window(SystemFonts::none());
    show(&mut app);
    let before = drawn(&mut app);
    app.system_fonts = provider();
    let arrived = drawn(&mut app);
    let next = drawn(&mut app);

    let mut started = window(provider());
    show(&mut started);
    let want = drawn(&mut started);
    assert_ne!(before, want, "the font's widths differ from the box's");
    assert_eq!(next, want, "the frame after the fonts arrived");
    assert_eq!(arrived, want, "the frame the fonts arrived in");
}

#[test]
fn accessible_repo_names_follow_context_and_tab_changes() {
    let mut app = chrome_app(2, "api", |_| {});
    app.ctx.enable_accesskit();
    let labels = |app: &mut ClientApp, ws| {
        app.show(ws);
        let out = step(app, Vec::new());
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        let mut labels: Vec<_> = update
            .nodes
            .iter()
            .filter_map(|(_, node)| node.label())
            .filter(|label| label.contains(", repo "))
            .map(str::to_owned)
            .collect();
        labels.sort();
        labels
    };
    let mut ws = workspace(2, "api");
    let repo = |dir: &str| WirePath::new(format!("/home/u/{dir}/repo/.git")).unwrap();
    ws.terminals[0].context.as_mut().unwrap().repo = repo("work");
    ws.terminals[1].context.as_mut().unwrap().repo = repo("forks");
    assert_eq!(
        labels(&mut app, ws.clone()),
        [
            "tab 01, Working, repo work/repo",
            "tab 02, Working, repo forks/repo"
        ]
    );

    // Two tabs in the same clone need only the repository name.
    ws.terminals[1].context.as_mut().unwrap().repo = repo("work");
    assert_eq!(
        labels(&mut app, ws.clone()),
        ["tab 01, Working, repo repo", "tab 02, Working, repo repo"]
    );
    ws.terminals[1].context.as_mut().unwrap().repo = repo("other");
    assert_eq!(
        labels(&mut app, ws.clone()),
        [
            "tab 01, Working, repo work/repo",
            "tab 02, Working, repo other/repo"
        ]
    );

    ws.tabs = [ws.tabs[0].clone()].into();
    ws.terminals = [ws.terminals[0].clone()].into();
    assert_eq!(labels(&mut app, ws), ["tab 01, Working, repo repo"]);
}
