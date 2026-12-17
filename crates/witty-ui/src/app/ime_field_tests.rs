//! The input method in the window's own fields, the search bar and the
//! Overview's search box (#161), through the real `ClientApp`: a commit goes
//! into the field, keys during a preedit edit nothing, the platform is told
//! where the field's caret is, and a composition ends when the field loses
//! the keyboard.

use egui::{IMEPurpose, Key, Modifiers};
use witty_protocol::ClientMsg;

use super::ClientApp;
use super::overview_tests::{row_center, with_overview};
use super::test_support::{FrameIn, shapes, term};
use crate::chrome::{MIN_CONTRAST, chrome_colors, contrast32};
use crate::term_view::TermView;
use crate::test_events::{commit, preedit, press, press_with, text};

/// The patterns of the searches in `sent`.
fn searches(sent: &[ClientMsg]) -> Vec<String> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Search { query, .. } => Some(query.pattern.as_str().to_owned()),
            _ => None,
        })
        .collect()
}

/// Whether `sent` types text into a terminal.
fn typed(sent: &[ClientMsg]) -> bool {
    sent.iter().any(|m| matches!(m, ClientMsg::Text { .. }))
}

/// The keyboard on terminal 1, its search bar open, one frame drawn.
pub(super) fn bar_open() -> ClientApp {
    let mut app = ClientApp::keyboard_on_1();
    app.open_search(term(1));
    app.frame(Vec::new());
    app.take_sent();
    app
}

fn query(app: &ClientApp) -> Option<String> {
    app.mode.search().map(|b| b.query().to_owned())
}

/// The Overview open over terminals 1 and 2, the keys in its search box.
pub(super) fn box_open() -> ClientApp {
    let mut app = with_overview();
    app.frame(FrameIn::new(vec![press_with(Key::F, Modifiers::CTRL)]).after(0.1));
    app.take_sent();
    app
}

fn box_query(app: &ClientApp) -> Option<String> {
    app.overview.as_ref().map(|ov| ov.list_options().query)
}

#[test]
fn a_commit_in_the_search_bar_goes_into_its_query() {
    let mut app = bar_open();
    let out = app
        .frame(vec![preedit("ni")])
        .platform_output
        .ime
        .expect("the input method is on");
    assert_eq!(
        out.purpose,
        IMEPurpose::Normal,
        "a text field, not a terminal"
    );
    assert!(app.ime.showing());
    assert_eq!(
        query(&app).as_deref(),
        Some(""),
        "a preedit is not the query"
    );
    app.frame(vec![commit("你")]);
    assert!(!app.ime.showing());
    assert_eq!(query(&app).as_deref(), Some("你"));
    let sent = app.take_sent();
    assert_eq!(searches(&sent), ["你"], "the new query searches");
    assert!(!typed(&sent), "nothing reaches the terminal");
}

#[test]
fn a_commit_with_no_preedit_goes_into_the_search_bar() {
    let mut app = bar_open();
    app.frame(vec![text("a"), commit("你"), text("b")]);
    assert_eq!(query(&app).as_deref(), Some("a你b"));
    assert!(!typed(&app.take_sent()));
}

#[test]
fn keys_during_a_preedit_edit_nothing_in_the_search_bar() {
    let mut app = bar_open();
    app.frame(vec![text("a")]);
    app.take_sent();
    app.frame(vec![
        preedit("n"),
        press(Key::Backspace),
        text("b"),
        press(Key::Enter),
        press(Key::Escape),
    ]);
    assert_eq!(query(&app).as_deref(), Some("a"), "no key edits the query");
    assert!(
        app.mode.search().is_some(),
        "Escape went to the input method"
    );
    assert_eq!(searches(&app.take_sent()), Vec::<String>::new());
    // The composition ends: keys are the bar's again.
    app.frame(vec![preedit(""), press(Key::Backspace)]);
    assert_eq!(query(&app).as_deref(), Some(""));
}

#[test]
fn the_platform_is_told_where_the_search_bars_caret_is() {
    let mut app = bar_open();
    let short = app.frame(vec![preedit("n")]).platform_output.ime;
    let long = app.frame(vec![preedit("nihao")]).platform_output.ime;
    let (Some(short), Some(long)) = (short, long) else {
        panic!("the input method is on");
    };
    let (_, pane) = app.pane_rects(term(1));
    assert!(pane.contains_rect(short.rect), "the bar is over its pane");
    assert!(
        short.rect.contains(short.cursor_rect.center()),
        "the caret is in the bar"
    );
    assert!(
        long.cursor_rect.left() > short.cursor_rect.left(),
        "the caret follows the preedit: {short:?} then {long:?}"
    );
}

#[test]
fn the_search_bar_closing_ends_its_composition() {
    let mut app = bar_open();
    app.frame(vec![preedit("ni")]);
    // Closed from the menu (Edit ▸ Find again): the keyboard is the
    // terminal's at once.
    app.end_mode();
    let out = app
        .frame(vec![commit("你")])
        .platform_output
        .ime
        .expect("the terminal's input method");
    assert_eq!(out.purpose, IMEPurpose::Terminal);
    assert!(out.should_interrupt_composition);
    assert!(!app.ime.showing());
    assert!(
        !typed(&app.take_sent()),
        "the bar's commit is not typed into the terminal"
    );
    // A new composition after the interrupt goes to the terminal.
    app.frame(vec![commit("吗")]);
    assert!(typed(&app.take_sent()));
}

#[test]
fn a_terminal_composition_ends_when_the_search_bar_opens() {
    let mut app = ClientApp::keyboard_on_1();
    app.frame(vec![preedit("ni")]);
    assert!(app.mirror.term(term(1)).is_some_and(TermView::has_preedit));
    app.open_search(term(1));
    let out = app
        .frame(vec![commit("你")])
        .platform_output
        .ime
        .expect("the bar's input method");
    assert_eq!(out.purpose, IMEPurpose::Normal);
    assert!(out.should_interrupt_composition);
    assert!(!app.mirror.term(term(1)).is_some_and(TermView::has_preedit));
    assert_eq!(
        query(&app).as_deref(),
        Some(""),
        "the late commit is dropped"
    );
    assert!(!typed(&app.take_sent()));
}

#[test]
fn the_setting_turns_the_input_method_off_in_the_search_bar() {
    let mut app = bar_open();
    app.settings.get_mut().keyboard.ime = false;
    assert_eq!(app.frame(Vec::new()).platform_output.ime, None);
    app.frame(vec![preedit("ni"), commit("你")]);
    assert!(!app.ime.showing());
    assert_eq!(query(&app).as_deref(), Some(""));
}

#[test]
fn a_commit_in_the_overviews_search_box_goes_into_its_query() {
    let mut app = box_open();
    let out = app
        .frame(vec![preedit("ni")])
        .platform_output
        .ime
        .expect("the input method is on");
    assert_eq!(out.purpose, IMEPurpose::Normal);
    assert_eq!(box_query(&app).as_deref(), Some(""));
    // Keys during the preedit edit nothing and close nothing.
    app.frame(vec![press(Key::Backspace), text("b"), press(Key::Escape)]);
    assert!(app.overview.is_some());
    app.frame(vec![commit("你")]);
    assert_eq!(box_query(&app).as_deref(), Some("你"));
    assert!(!typed(&app.take_sent()));
}

#[test]
fn the_platform_is_told_where_the_search_boxs_caret_is() {
    let mut app = box_open();
    let short = app.frame(vec![preedit("n")]).platform_output.ime;
    let long = app.frame(vec![preedit("nihao")]).platform_output.ime;
    let (Some(short), Some(long)) = (short, long) else {
        panic!("the input method is on");
    };
    assert!(short.rect.contains(short.cursor_rect.center()));
    assert!(long.cursor_rect.left() > short.cursor_rect.left());
}

#[test]
fn the_overview_runs_the_input_method_only_in_its_search_box() {
    let mut app = with_overview();
    assert_eq!(
        app.frame(Vec::new()).platform_output.ime,
        None,
        "the list has the keys"
    );
    app.frame(vec![preedit("ni"), commit("你")]);
    assert_eq!(box_query(&app).as_deref(), Some(""));
    let mut app = box_open();
    app.frame(vec![preedit("ni")]);
    app.close_overview();
    let out = app
        .frame(vec![commit("你")])
        .platform_output
        .ime
        .expect("the terminal's input method");
    assert!(out.should_interrupt_composition);
    assert!(!typed(&app.take_sent()));
}

#[test]
fn a_click_that_takes_the_keys_from_the_search_box_ends_its_composition_at_once() {
    let mut app = box_open();
    app.frame(vec![preedit("ni")]);
    // A click on a row gives the list the keys, when the release is drawn.
    let at = row_center(&app, 1);
    for pressed in [true, false] {
        app.frame(
            FrameIn::new(vec![
                egui::Event::PointerMoved(at),
                crate::test_events::primary(at, pressed),
            ])
            .after(0.1),
        );
    }
    // The next frame's Escape is the list's (it closes the Overview, the
    // search being empty), not the composition's.
    app.frame(FrameIn::new(vec![press(Key::Escape)]).after(0.1));
    assert!(!app.ime.showing());
    assert!(app.overview.is_none(), "the Escape reached the list");
}

#[test]
fn the_search_boxs_caret_stays_in_the_box() {
    let mut app = box_open();
    app.frame(vec![text(&"a".repeat(80))]);
    // A long preedit converted from its start: the caret is near the
    // preedit's start, far left of its end.
    let converting = egui::Event::Ime(egui::ImeEvent::Preedit {
        text: "nihao".repeat(12),
        active_range_chars: Some(0..2),
    });
    let out = app
        .frame(vec![converting])
        .platform_output
        .ime
        .expect("the input method is on");
    assert!(
        out.rect.contains(out.cursor_rect.center()),
        "{:?} in {:?}",
        out.cursor_rect,
        out.rect
    );
}

#[test]
fn a_long_preedit_keeps_the_search_bar_in_its_pane() {
    let (_, pane) = bar_open().pane_rects(term(1));
    // A preedit wider than the pane, its caret at its end, then at its start
    // (the input method converting its first characters).
    for active in [None, Some(0..2)] {
        let mut app = bar_open();
        app.frame(vec![text(&"a".repeat(40))]);
        let long = egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "nihao".repeat(30),
            active_range_chars: active.clone(),
        });
        // The bar is placed by its right edge from last frame's size, so
        // the frame it grows in draws it out of place; egui draws the next
        // frame at once after any input (`InputState::wants_repaint_after`),
        // which puts it back.
        let grew = app.frame(vec![long]);
        assert!(
            grew.viewport_output
                .get(&egui::ViewportId::ROOT)
                .is_some_and(|v| v.repaint_delay.is_zero()),
            "the next frame follows at once"
        );
        let out = app
            .frame(Vec::new())
            .platform_output
            .ime
            .expect("the input method is on");
        assert!(
            pane.contains_rect(out.rect),
            "{active:?}: {:?} in {pane:?}",
            out.rect
        );
        assert!(
            out.rect.contains(out.cursor_rect.center()),
            "{active:?}: {:?} in {:?}",
            out.cursor_rect,
            out.rect
        );
    }
}

#[test]
fn an_active_preedit_reads() {
    // The range being converted is on a fill of its own: in the search bar and
    // in the Overview's box its text reads on it.
    for name in ["crisp-dark", "solarized-light"] {
        for open in [bar_open, box_open] {
            let mut app = open();
            app.chrome = chrome_colors(&witty_config::scheme(name).expect("a built-in scheme"));
            crate::chrome::apply_style(&app.ctx, &app.chrome);
            let converting = egui::Event::Ime(egui::ImeEvent::Preedit {
                text: "nihao".to_owned(),
                active_range_chars: Some(0..2),
            });
            let out = app.frame(FrameIn::new(vec![converting]).after(0.1));
            let active: Vec<_> = shapes(&out)
                .into_iter()
                .filter_map(|s| match s {
                    egui::Shape::Text(t) => Some(t.galley.job.sections.clone()),
                    _ => None,
                })
                .flatten()
                .map(|s| s.format)
                .filter(|f| f.background == app.chrome.highlight)
                .collect();
            let [f] = &active[..] else {
                panic!("{name}: one active range: {active:?}");
            };
            let r = contrast32(f.color, f.background);
            assert!(r >= MIN_CONTRAST, "{name}: {:?} reads {r:.2}", f.color);
            assert_eq!(f.underline.color, f.color, "{name}: its underline too");
        }
    }
}
