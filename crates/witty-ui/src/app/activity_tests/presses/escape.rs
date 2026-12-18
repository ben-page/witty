//! Escape with an output selected and a menu or Find open over the panes.
//! Both the selection and the terminal tell us who took the key.

use egui::{Event, Key, Modifiers, Popup};
use witty_protocol::{ClientMsg, KeyCode, KeyKind, KeyName, ServerMsg};

use super::super::selection::escape;
use super::{ClientApp, big_frame, laid_out, open_menu, selected_activity_output, term};
use crate::command::Command;
use crate::test_events::{press, release, tap};

const ESC: KeyCode = KeyCode::Named(KeyName::Escape);
const PAIR: [(KeyCode, KeyKind); 2] = [(ESC, KeyKind::Press), (ESC, KeyKind::Release)];

fn keys(app: &ClientApp) -> Vec<(KeyCode, KeyKind)> {
    app.take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::Key { term: t, event } => {
                assert_eq!(t, term(1));
                Some((event.key, event.kind))
            }
            ClientMsg::Text { .. } => panic!("unexpected text {m:?}"),
            _ => None,
        })
        .collect()
}

fn kept(app: &ClientApp) {
    assert_eq!(keys(app), []);
    assert!(app.activity_outputs.has_selection(), "the selection stays");
}

fn next_escape_is_the_panes(app: &mut ClientApp) {
    escape(app);
    assert_eq!(keys(app), PAIR);
    assert!(!app.activity_outputs.has_selection(), "the selection ended");
}

fn edit(app: &mut ClientApp) {
    open_menu(app, "Edit");
    kept(app);
}

fn find(app: &mut ClientApp) {
    app.run(Command::Find(term(1)));
    laid_out(app);
    assert!(app.mode.search().is_some());
    kept(app);
}

fn menu_bar(app: &mut ClientApp) {
    app.toggle_menu_mode();
    laid_out(app);
    assert!(app.mode.menu().is_some());
    kept(app);
}

#[test]
fn escape_closes_the_mouse_menu_only_even_with_witty_mode_off() {
    for on in [true, false] {
        let mut app = selected_activity_output();
        app.deliver(ServerMsg::WittyMode { on });
        edit(&mut app);
        escape(&mut app);
        assert!(!Popup::is_any_open(&app.ctx));
        kept(&app);
        next_escape_is_the_panes(&mut app);
    }
}

#[test]
fn escaping_keyboard_edit_and_then_the_bar_leaves_the_selection() {
    let mut app = selected_activity_output();
    menu_bar(&mut app);
    big_frame(&mut app, tap(Key::E));
    escape(&mut app);
    assert!(app.mode.menu().is_some(), "back to the bar");
    kept(&app);
    escape(&mut app);
    assert!(app.mode.menu().is_none(), "out of menu mode");
    kept(&app);
    next_escape_is_the_panes(&mut app);
}

#[test]
fn escape_closes_only_the_mouse_menu_over_find() {
    let mut app = selected_activity_output();
    find(&mut app);
    edit(&mut app);
    escape(&mut app);
    assert!(!Popup::is_any_open(&app.ctx));
    assert!(app.mode.search().is_some(), "Find stays open");
    kept(&app);
    escape(&mut app);
    assert!(app.mode.search().is_none());
    kept(&app);
    next_escape_is_the_panes(&mut app);
}

fn up() -> Event {
    release(Key::Escape, Modifiers::NONE)
}

/// egui sets repeat when a press arrives while Escape is still down.
fn held_escape_closes_once(open: fn(&mut ClientApp)) {
    let mut app = selected_activity_output();
    open(&mut app);
    big_frame(&mut app, vec![press(Key::Escape)]);
    assert!(!Popup::is_any_open(&app.ctx));
    assert!(app.mode.menu().is_none());
    assert!(app.mode.search().is_none());
    kept(&app);
    big_frame(&mut app, vec![press(Key::Escape)]);
    big_frame(&mut app, vec![up()]);
    kept(&app);
    next_escape_is_the_panes(&mut app);
}

#[test]
fn holding_escape_closes_the_mouse_menu_once() {
    held_escape_closes_once(edit);
}

#[test]
fn holding_escape_leaves_menu_mode_once() {
    held_escape_closes_once(menu_bar);
}

#[test]
fn holding_escape_closes_find_once() {
    held_escape_closes_once(find);
}

#[test]
fn two_taps_in_the_same_frame_dismiss_the_popup_then_reach_the_panes() {
    let mut app = selected_activity_output();
    edit(&mut app);
    big_frame(&mut app, [tap(Key::Escape), tap(Key::Escape)].concat());
    assert!(!Popup::is_any_open(&app.ctx));
    assert_eq!(keys(&app), PAIR);
    assert!(!app.activity_outputs.has_selection());
}

#[test]
fn another_key_after_the_dismissal_in_the_same_frame_reaches_the_terminal() {
    let mut app = selected_activity_output();
    edit(&mut app);
    big_frame(&mut app, [tap(Key::Escape), tap(Key::F5)].concat());
    let f5 = KeyCode::Named(KeyName::F(5));
    assert_eq!(keys(&app), [(f5, KeyKind::Press), (f5, KeyKind::Release)]);
    assert!(app.activity_outputs.has_selection());
}

#[test]
fn opening_a_popup_does_not_steal_a_release_the_terminal_is_owed() {
    let mut app = selected_activity_output();
    big_frame(&mut app, vec![press(Key::Escape)]);
    assert_eq!(keys(&app), [(ESC, KeyKind::Press)]);
    open_menu(&mut app, "Edit");
    big_frame(&mut app, vec![up()]);
    assert_eq!(keys(&app), [(ESC, KeyKind::Release)]);
    assert!(Popup::is_any_open(&app.ctx));
    escape(&mut app);
    assert!(!Popup::is_any_open(&app.ctx));
    assert_eq!(keys(&app), []);
}

#[test]
fn a_held_pane_escape_still_repeats_when_no_menu_took_it() {
    let mut app = selected_activity_output();
    big_frame(&mut app, vec![press(Key::Escape)]);
    big_frame(&mut app, vec![press(Key::Escape), up()]);
    assert_eq!(keys(&app), [PAIR[0], (ESC, KeyKind::Repeat), PAIR[1]]);
}

#[test]
fn lost_key_up_at_focus_loss_does_not_swallow_the_next_escape() {
    use super::super::selection::big;
    use crate::app::test_support::FrameIn;

    let mut app = selected_activity_output();
    edit(&mut app);
    big_frame(&mut app, vec![press(Key::Escape)]);
    kept(&app);
    app.frame(
        FrameIn::new(vec![Event::WindowFocused(false)])
            .screen(big())
            .focused(false),
    );
    big_frame(&mut app, vec![Event::WindowFocused(true)]);
    kept(&app);
    next_escape_is_the_panes(&mut app);
}

#[test]
fn an_escape_in_a_preedit_leaves_the_selection() {
    use crate::test_events::preedit;

    let mut app = selected_activity_output();
    big_frame(&mut app, vec![preedit("ni")]);
    assert!(app.ime.showing());
    escape(&mut app);
    kept(&app);
    big_frame(&mut app, vec![preedit("")]);
    next_escape_is_the_panes(&mut app);
}
