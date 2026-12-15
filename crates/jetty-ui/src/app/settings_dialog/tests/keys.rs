//! Escape in the settings dialog: a text field focused takes the first one
//! (the search box clears, a number being typed is abandoned), and the next
//! is the dialog's. A recording row, an open question and an open drop-down
//! keep their own rules. Shift+Escape is not a field's: egui keeps the focus.

use egui::{Event, Key, Modifiers, Popup};

use super::*;
use crate::app::test_support::text;
use crate::test_events::{press, press_with};

/// An app with the dialog open on `category`'s page, shown for a few
/// frames.
fn page_app(category: Category) -> ClientApp {
    let mut app = ClientApp::for_test();
    assert!(app.open_dialog(dialog_with(Settings::default(), |d| {
        d.category = category;
    })));
    app.show_dialog(big(), 4, Vec::new());
    app
}

/// A frame with Escape pressed.
fn escape(app: &mut ClientApp) {
    app.show_dialog(big(), 1, vec![press(Key::Escape)]);
}

/// Clicks the field whose hint is `hint`, then types `t` into it.
fn type_into(app: &mut ClientApp, hint: &str, t: &str) {
    let out = app.show_dialog(big(), 1, Vec::new());
    let at = text(&out, hint).1.center();
    click(app, big(), at);
    app.show_dialog(big(), 1, vec![Event::Text(t.to_owned())]);
    assert!(app.ctx.text_edit_focused(), "{hint} has the focus");
}

/// Clicks the search box, then types `t` into it.
fn search_for(app: &mut ClientApp, t: &str) {
    type_into(app, "Search settings", t);
    assert_eq!(the_dialog(app).query, t, "typed into the search box");
}

#[test]
fn escape_in_the_search_clears_it_and_keeps_the_dialog() {
    let mut app = page_app(Category::Appearance);
    search_for(&mut app, "tab");
    escape(&mut app);
    assert!(app.dialog.is_open(), "the search box took Escape");
    assert_eq!(the_dialog(&mut app).query, "", "and cleared");
    escape(&mut app);
    assert!(!app.dialog.is_open(), "the second Escape closes");
}

#[test]
fn shift_escape_in_the_search_is_the_dialogs() {
    let mut app = page_app(Category::Appearance);
    search_for(&mut app, "tab");
    app.show_dialog(big(), 1, vec![press_with(Key::Escape, Modifiers::SHIFT)]);
    assert!(
        !app.dialog.is_open(),
        "egui keeps the focus for Shift+Escape, so the field did not take it"
    );
}

#[test]
fn escape_while_typing_a_number_abandons_it() {
    let scrollback = entry("scrollback_lines").expect("entry");
    let mut app = page_app(Category::Terminal);
    let before = the_dialog(&mut app).draft.value(scrollback);
    let out = app.show_dialog(big(), 1, Vec::new());
    click(&mut app, big(), control(&out, "Scrollback").center());
    app.show_dialog(big(), 1, vec![Event::Text("5".to_owned())]);
    assert!(app.ctx.text_edit_focused(), "typing a number");
    escape(&mut app);
    assert!(app.dialog.is_open(), "the number took Escape");
    let out = app.show_dialog(big(), 2, Vec::new());
    assert_eq!(the_dialog(&mut app).draft.value(scrollback), before);
    assert!(!the_dialog(&mut app).draft.is_dirty(), "abandoned");
    assert!(
        !texts(&out).iter().any(|(t, _)| t == "5"),
        "the typed text is gone"
    );
    escape(&mut app);
    assert!(!app.dialog.is_open(), "the second Escape closes");
}

#[test]
fn escape_with_no_field_focused_closes() {
    let mut app = page_app(Category::Appearance);
    escape(&mut app);
    assert!(!app.dialog.is_open());
}

#[test]
fn escape_after_a_field_lost_the_focus_closes() {
    let mut app = page_app(Category::Appearance);
    search_for(&mut app, "tab");
    // A click in the well's margin takes the focus from the box.
    let at = egui::pos2(pane_left(&app) + 4.0, dialog_rect(&app).center().y);
    click(&mut app, big(), at);
    assert!(!app.ctx.text_edit_focused());
    escape(&mut app);
    assert!(!app.dialog.is_open(), "no field had the focus");
}

#[test]
fn escape_after_a_focused_field_stopped_being_drawn_closes() {
    let mut app = page_app(Category::Shortcuts);
    type_into(&mut app, "Filter shortcuts", "new");
    // Another page: the filter is not drawn, and egui drops its focus.
    the_dialog(&mut app).category = Category::Appearance;
    app.show_dialog(big(), 1, Vec::new());
    escape(&mut app);
    assert!(!app.dialog.is_open(), "no field had the focus");
}

#[test]
fn a_recording_row_takes_escape_before_a_focused_field() {
    let mut app = page_app(Category::Shortcuts);
    type_into(&mut app, "Filter shortcuts", "new");
    let d = the_dialog(&mut app);
    d.recorder.start(jetty_config::ShortcutOwner::Action(
        jetty_config::Action::NewTab,
    ));
    app.show_dialog(big(), 1, Vec::new());
    escape(&mut app);
    assert!(app.dialog.is_open(), "Escape ended the recording only");
    let d = the_dialog(&mut app);
    assert!(!d.is_recording() && !d.draft.is_dirty());
    assert_eq!(d.shortcut_filter, "new");
    escape(&mut app);
    assert!(!app.dialog.is_open(), "the next Escape closes");
}

#[test]
fn an_open_question_takes_escape_before_a_focused_field() {
    let mut app = page_app(Category::Appearance);
    search_for(&mut app, "tab");
    the_dialog(&mut app).ask(
        crate::settings_dialog::shortcuts::ShortcutQuestion::ClearMenuChords {
            modifiers: SettingValue::List(vec!["alt".to_owned()]),
            holders: Vec::new(),
        },
    );
    escape(&mut app);
    assert!(app.dialog.is_open(), "Escape closed the question only");
    assert!(the_dialog(&mut app).open_question().is_none());
    assert_eq!(the_dialog(&mut app).query, "tab", "the question's Escape");
    app.show_dialog(big(), 1, Vec::new());
    escape(&mut app);
    assert!(!app.dialog.is_open(), "the next Escape closes");
}

#[test]
fn an_open_drop_down_takes_escape_before_the_dialog() {
    let mut app = page_app(Category::Appearance);
    search_for(&mut app, "colour");
    let out = app.show_dialog(big(), 2, Vec::new());
    click(&mut app, big(), control(&out, "Colour scheme").center());
    assert!(Popup::is_any_open(&app.ctx), "the drop-down is open");
    escape(&mut app);
    app.show_dialog(big(), 1, Vec::new());
    assert!(app.dialog.is_open(), "Escape closed the drop-down only");
    assert!(!Popup::is_any_open(&app.ctx));
    assert_eq!(
        the_dialog(&mut app).query,
        "colour",
        "the drop-down's Escape"
    );
    escape(&mut app);
    assert!(!app.dialog.is_open(), "the next Escape closes");
}
