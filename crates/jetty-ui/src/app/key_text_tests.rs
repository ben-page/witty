//! A key press a mode takes before the key router types nothing through the
//! real `ClientApp` (see `test_support`): the search bar closed by its chord
//! and select mode left by its chord (#220), and the press that ends any
//! mode, a dialog or the Overview, and the palette chord held down after it
//! closes the palette, which does not reopen it.

use egui::{Event, Key, Modifiers};
use jetty_config::{Action, parse_chord};
use jetty_protocol::{ClientMsg, KeyKind, SplitDir, TerminalId};

use super::test_support::{AREA, split, term, term_view};
use super::{ClientApp, Dialog};
use crate::test_events::{key_event, press, press_with, release, text};

/// An Alt chord's press, the `Text` egui-winit sends for it, and its release:
/// one frame's worth of the chord.
fn alt_chord(key: Key, t: &str) -> Vec<Event> {
    vec![
        press_with(key, Modifiers::ALT),
        text(t),
        release(key, Modifiers::ALT),
    ]
}

/// Terminals 1 and 2 side by side, the keyboard on terminal 1, `action`
/// bound to `chord` (a chord egui-winit sends `Text` for). One frame has
/// run.
fn app_with(chord: &str, action: Action) -> ClientApp {
    let mut app = ClientApp::for_test();
    // The chord under test is an Alt chord; Alt is not a menu chord here.
    app.settings.get_mut().menus.chord_modifiers = vec![jetty_config::ChordModifier::Ctrl];
    app.bindings.retain(|(_, a)| *a != action);
    app.bindings
        .push((parse_chord(chord).expect("valid chord"), action));
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 100, 0));
    app.add_term(term(2), term_view(80, 24, 100, 0));
    app.mirror.focus(term(1));
    app.frame(Vec::new());
    app
}

/// What reached terminal `to` as typing: key presses' text and plain text.
fn typed(sent: &[ClientMsg], to: TerminalId) -> Vec<String> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Key { term, event } if *term == to && event.kind == KeyKind::Press => {
                Some(format!("key {:?} {:?}", event.key, event.text))
            }
            ClientMsg::Text { term, text } if *term == to => Some(format!("text {text:?}")),
            _ => None,
        })
        .collect()
}

#[test]
fn closing_the_search_bar_by_its_chord_types_nothing() {
    let mut app = app_with("alt+f", Action::Find);
    // egui-winit sends Alt chords' text (only Ctrl and Cmd withhold it).
    app.frame(vec![press_with(Key::F, Modifiers::ALT), text("f")]);
    assert!(app.mode.search().is_some(), "the chord opens the bar");
    assert_eq!(
        app.mode.search().map(crate::search::SearchBar::query),
        Some("")
    );
    app.take_sent();

    app.frame(vec![press_with(Key::F, Modifiers::ALT), text("f")]);
    assert!(app.mode.search().is_none(), "the chord closes the bar");
    assert_eq!(typed(&app.take_sent(), term(1)), Vec::<String>::new());

    // A second key in the same frame types as usual.
    app.frame(vec![press_with(Key::F, Modifiers::ALT), text("f")]);
    app.take_sent();
    app.frame(vec![
        press_with(Key::F, Modifiers::ALT),
        text("f"),
        press(Key::B),
        text("b"),
    ]);
    assert!(app.mode.search().is_none());
    assert_eq!(
        typed(&app.take_sent(), term(1)),
        ["key Char('b') \"b\""],
        "only the second key types"
    );

    // A `Text` in a later frame belongs to no key of the closing frame
    // (egui-winit sends a key's text in the same frame, right after it): it
    // is typed, as a `Text` after a shortcut's frame is.
    app.frame(vec![press_with(Key::F, Modifiers::ALT), text("f")]);
    app.take_sent();
    app.frame(vec![press_with(Key::F, Modifiers::ALT)]);
    assert!(app.mode.search().is_none());
    app.frame(vec![text("f")]);
    assert_eq!(typed(&app.take_sent(), term(1)), ["text \"f\""]);
}

#[test]
fn leaving_select_mode_by_its_chord_types_nothing() {
    let mut app = app_with("alt+m", Action::SelectMode);
    app.frame(vec![press_with(Key::M, Modifiers::ALT), text("m")]);
    assert!(app.mode.select().is_some(), "the chord enters select mode");
    app.take_sent();

    app.frame(vec![press_with(Key::M, Modifiers::ALT), text("m")]);
    assert!(app.mode.select().is_none(), "the chord leaves select mode");
    assert_eq!(typed(&app.take_sent(), term(1)), Vec::<String>::new());

    // A second key in the same frame types as usual.
    app.frame(vec![press_with(Key::M, Modifiers::ALT), text("m")]);
    app.take_sent();
    app.frame(vec![
        press_with(Key::M, Modifiers::ALT),
        text("m"),
        press(Key::B),
        text("b"),
    ]);
    assert!(app.mode.select().is_none());
    assert_eq!(
        typed(&app.take_sent(), term(1)),
        ["key Char('b') \"b\""],
        "only the second key types"
    );

    // A `Text` in a later frame is typed (see the search bar's test).
    app.frame(vec![press_with(Key::M, Modifiers::ALT), text("m")]);
    app.take_sent();
    app.frame(vec![press_with(Key::M, Modifiers::ALT)]);
    assert!(app.mode.select().is_none());
    app.frame(vec![text("m")]);
    assert_eq!(typed(&app.take_sent(), term(1)), ["text \"m\""]);
}

/// Whether the mode, dialog or Overview a case is about is on.
type IsOn = fn(&ClientApp) -> bool;

/// The press that ends a mode, a dialog or the Overview, with the `Text` that
/// follows it in its frame, types nothing into the terminal: neither the key
/// nor its text. Each mode is entered and left by an Alt chord egui-winit
/// sends `Text` for (entering types nothing either); a dialog opens on its
/// chord in the key pass, and ends on Escape in its own pass, after the keys
/// (the window's order).
#[test]
fn the_press_that_ends_any_mode_types_nothing() {
    let chords: [(&str, Action, Key, &str, IsOn); 5] = [
        ("search bar", Action::Find, Key::F, "f", |a| {
            a.mode.search().is_some()
        }),
        ("select mode", Action::SelectMode, Key::M, "m", |a| {
            a.mode.select().is_some()
        }),
        ("menu mode", Action::MenuMode, Key::U, "u", |a| {
            a.mode.menu().is_some()
        }),
        ("resize mode", Action::ResizeMode, Key::Z, "z", |a| {
            a.mode.resize().is_some()
        }),
        ("Overview", Action::OpenOverview, Key::O, "o", |a| {
            a.overview.is_some()
        }),
    ];
    let mut leaks = Vec::new();
    for (what, action, key, t, is_on) in chords {
        let mut app = app_with(&format!("alt+{t}"), action);
        app.frame(alt_chord(key, t));
        assert!(is_on(&app), "{what}: the chord turns it on");
        let entering = typed(&app.take_sent(), term(1));
        app.frame(alt_chord(key, t));
        assert!(!is_on(&app), "{what}: the chord turns it off");
        let leaving = typed(&app.take_sent(), term(1));
        if !entering.is_empty() || !leaving.is_empty() {
            leaks.push(format!(
                "{what}: entering {entering:?}, leaving {leaving:?}"
            ));
        }
    }

    // Holding the chord that left menu mode: its repeats, and their text, are
    // menu mode's until the next fresh press.
    let mut app = app_with("alt+u", Action::MenuMode);
    app.frame(alt_chord(Key::U, "u"));
    app.frame(vec![press_with(Key::U, Modifiers::ALT), text("u")]);
    assert!(app.mode.menu().is_none());
    app.take_sent();
    let repeat = Event::Key {
        key: Key::U,
        physical_key: Some(Key::U),
        pressed: true,
        repeat: true,
        modifiers: Modifiers::ALT,
    };
    app.frame(vec![repeat.clone(), text("u"), repeat, text("u")]);
    let held = typed(&app.take_sent(), term(1));
    if !held.is_empty() {
        leaks.push(format!("menu mode's chord held: {held:?}"));
    }

    // Resize mode's Escape and Enter finish it.
    for finish in [Key::Escape, Key::Enter] {
        let mut app = app_with("alt+z", Action::ResizeMode);
        app.frame(alt_chord(Key::Z, "z"));
        assert!(app.mode.resize().is_some());
        app.take_sent();
        app.frame(vec![press(finish), release(finish, Modifiers::NONE)]);
        assert!(
            app.mode.resize().is_none(),
            "{finish:?} finishes resize mode"
        );
        let leaving = typed(&app.take_sent(), term(1));
        if !leaving.is_empty() {
            leaks.push(format!("resize mode by {finish:?}: {leaving:?}"));
        }
    }

    // A dialog opened by its chord in the key pass: the chord's text, in the
    // same frame, is not typed into the terminal.
    let mut app = app_with("alt+p", Action::CommandPalette);
    app.frame(alt_chord(Key::P, "p"));
    assert!(app.dialog.is_open(), "the chord opens the palette");
    let opening = typed(&app.take_sent(), term(1));
    if !opening.is_empty() {
        leaks.push(format!("dialog opened by its chord: {opening:?}"));
    }

    // A dialog closed by Escape in its pass, which runs after the keys.
    let mut app = app_with("alt+f", Action::Find);
    assert!(app.open_dialog(Dialog::About));
    app.show_dialog(AREA, 3, Vec::new());
    app.take_sent();
    app.frame(vec![press(Key::Escape), text("q")]);
    assert!(!app.dialog.is_open(), "Escape closes the dialog");
    app.frame(vec![release(Key::Escape, Modifiers::NONE)]);
    let leaving = typed(&app.take_sent(), term(1));
    if !leaving.is_empty() {
        leaks.push(format!("dialog: {leaving:?}"));
    }
    assert_eq!(leaks, Vec::<String>::new());
}

#[test]
fn holding_the_chord_that_closed_the_palette_does_not_reopen_it() {
    let mut app = app_with("alt+p", Action::CommandPalette);
    app.frame(alt_chord(Key::P, "p"));
    assert!(app.dialog.is_open(), "the chord opens the palette");
    app.frame(vec![press_with(Key::P, Modifiers::ALT), text("p")]);
    assert!(!app.dialog.is_open(), "the chord closes the palette");
    // The key held down: the system repeats the press.
    for _ in 0..2 {
        app.frame(vec![key_event(Key::P, true, true, Modifiers::ALT)]);
        assert!(
            !app.dialog.is_open(),
            "a repeat does not reopen the palette"
        );
    }
}
