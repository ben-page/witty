//! A main key and its keypad twin held together, through the real `ClientApp` and egui, whose repeat flags are then
//! its own: each reaches the terminal with its own press, repeats and release.

use egui::{Event, Key, Modifiers};
use witty_config::{Action, parse_chord};
use witty_platform::{KeyAction, KeyMods, KeyRecord, KeypadKey, RecordedKey};
use witty_protocol::{ClientMsg, KeyCode, KeyKind, KeyName};

use super::ClientApp;
use super::keypad_tests::{in_the_overview_preview, keys_to};
use super::test_support::{FrameIn, term};
use crate::key_tags::FakeTap;
use crate::test_events::{key_event, text};

/// The main 5 and Keypad 5, by their evdev codes.
const MAIN: (RecordedKey, u32) = (RecordedKey::MainTwin(KeypadKey::Kp5), 6);
const KEYPAD: (RecordedKey, u32) = (RecordedKey::Keypad(KeypadKey::Kp5), 76);

const C5: KeyCode = KeyCode::Char('5');
const KP5: KeyCode = KeyCode::Named(KeyName::Kp5);

fn record((key, code): (RecordedKey, u32), action: KeyAction) -> KeyRecord {
    KeyRecord {
        key,
        action,
        code,
        mods: KeyMods::NUM_LOCK,
    }
}

/// A press of either 5, as egui-winit sends it: never called a repeat, since egui works that out.
fn down() -> Vec<Event> {
    vec![
        key_event(Key::Num5, true, false, Modifiers::NONE),
        text("5"),
    ]
}

fn up() -> Vec<Event> {
    vec![key_event(Key::Num5, false, false, Modifiers::NONE)]
}

/// `one` down, its twin `two` down and repeating, `one` up, two more repeats, `two` up: a frame each.
fn hold_both(app: &mut ClientApp, tap: &FakeTap, one: (RecordedKey, u32), two: (RecordedKey, u32)) {
    tap.push(record(one, KeyAction::Press));
    app.frame(down());
    tap.push(record(two, KeyAction::Press));
    app.frame(down());
    app.frame(down());
    tap.push(record(one, KeyAction::Release));
    app.frame(up());
    app.frame(down());
    app.frame(down());
    tap.push(record(two, KeyAction::Release));
    app.frame(up());
}

/// What the terminal gets from [`hold_both`], the twins named `one` and `two`.
fn both_held(one: KeyCode, two: KeyCode) -> [(KeyKind, KeyCode, String); 7] {
    let typed = |kind, key| (kind, key, "5".to_owned());
    [
        typed(KeyKind::Press, one),
        typed(KeyKind::Press, two),
        typed(KeyKind::Repeat, two),
        (KeyKind::Release, one, String::new()),
        typed(KeyKind::Repeat, two),
        typed(KeyKind::Repeat, two),
        (KeyKind::Release, two, String::new()),
    ]
}

#[test]
fn a_main_key_then_its_keypad_twin_each_keep_their_name() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    hold_both(&mut app, &tap, MAIN, KEYPAD);
    assert_eq!(keys_to(&app.take_sent(), term(1)), both_held(C5, KP5));
}

#[test]
fn a_keypad_key_then_its_main_twin_each_keep_their_name() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    hold_both(&mut app, &tap, KEYPAD, MAIN);
    assert_eq!(keys_to(&app.take_sent(), term(1)), both_held(KP5, C5));
}

#[test]
fn twins_held_in_the_overviews_preview_each_keep_their_name() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    in_the_overview_preview(&mut app);
    hold_both(&mut app, &tap, KEYPAD, MAIN);
    assert_eq!(keys_to(&app.take_sent(), term(1)), both_held(KP5, C5));
}

#[test]
fn a_main_press_after_both_lost_the_keyboard_is_one_plain_press() {
    // In the first frame with the keyboard back the tagger drops its record; in the next one it has it.
    for frames_back in [0, 1] {
        let tap = FakeTap::default();
        let mut app = ClientApp::with_key_tap(&tap);
        tap.push(record(KEYPAD, KeyAction::Press));
        app.frame(down());
        tap.push(record(MAIN, KeyAction::Press));
        app.frame(down());
        let lost = FrameIn::new(vec![Event::WindowFocused(false)]);
        app.frame(lost.focused(false));
        app.take_sent();
        for _ in 0..frames_back {
            app.frame(Vec::new());
        }
        tap.push(record(MAIN, KeyAction::Press));
        app.frame(down());
        assert_eq!(
            keys_to(&app.take_sent(), term(1)),
            [(KeyKind::Press, C5, "5".to_owned())]
        );
        app.frame(down());
        assert_eq!(
            keys_to(&app.take_sent(), term(1)),
            [(KeyKind::Repeat, C5, "5".to_owned())]
        );
        // The program was told of the focus change, so Keypad 5's lost release is owed to nobody.
        tap.push(record(MAIN, KeyAction::Release));
        app.frame(up());
        assert_eq!(
            keys_to(&app.take_sent(), term(1)),
            [(KeyKind::Release, C5, String::new())]
        );
    }
}

/// The app with Ctrl+5 bound to the Witty mode toggle, in the panes or with the keyboard in the Overview's preview.
fn toggling(tap: &FakeTap, in_overview: bool) -> ClientApp {
    let mut app = ClientApp::with_key_tap(tap);
    let toggle = (
        parse_chord("ctrl+5").expect("valid chord"),
        Action::ToggleWittyMode,
    );
    app.bindings.push(toggle.clone());
    app.toggle_only.push(toggle);
    if in_overview {
        in_the_overview_preview(&mut app);
    }
    app
}

/// How often the toggle flipped since the last call.
fn flips(app: &ClientApp) -> usize {
    app.take_sent()
        .iter()
        .filter(|m| matches!(m, ClientMsg::SetWittyMode { .. }))
        .count()
}

#[test]
fn a_toggles_chord_on_a_held_keys_twin_flips_it_once() {
    let ctrl = |pressed| vec![key_event(Key::Num5, pressed, false, Modifiers::CTRL)];
    for in_overview in [false, true] {
        let tap = FakeTap::default();
        let mut app = toggling(&tap, in_overview);
        tap.push(record(KEYPAD, KeyAction::Press));
        app.frame(down());
        assert_eq!(flips(&app), 0);
        // egui calls this press a repeat of Keypad 5's.
        tap.push(record(MAIN, KeyAction::Press));
        app.frame(ctrl(true));
        assert_eq!(flips(&app), 1, "Overview: {in_overview}");
        app.frame(ctrl(true));
        assert_eq!(flips(&app), 0, "its autorepeat");
        tap.push(record(KEYPAD, KeyAction::Release));
        app.frame(ctrl(false));
        // And this autorepeat a first press.
        app.frame(ctrl(true));
        app.frame(ctrl(true));
        assert_eq!(flips(&app), 0, "its autorepeat after Keypad 5 came up");
        tap.push(record(MAIN, KeyAction::Release));
        app.frame(ctrl(false));
        tap.push(record(MAIN, KeyAction::Press));
        app.frame(ctrl(true));
        assert_eq!(flips(&app), 1, "pressed again");
    }
}

#[test]
fn leaving_the_preview_releases_both_twins_and_text_only_multiply() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    in_the_overview_preview(&mut app);
    let multiply = (KeypadKey::Multiply.into(), 55);
    for k in [MAIN, KEYPAD, multiply] {
        tap.push(record(k, KeyAction::Press));
        app.frame(if k == multiply {
            vec![text("*")]
        } else {
            down()
        });
    }
    let kp_mul = KeyCode::Named(KeyName::KpMultiply);
    let sent = app.take_sent();
    assert_eq!(
        keys_to(&sent, term(1))
            .into_iter()
            .map(|(_, k, _)| k)
            .collect::<Vec<_>>(),
        [C5, KP5, kp_mul]
    );
    // The lock changed since the previous key pass.
    tap.set_mods(Some(KeyMods::CAPS_LOCK));
    super::overview_tests::select_term(&mut app, term(2));
    app.frame(FrameIn::idle());
    app.frame(down());
    app.frame(vec![text("*")]);
    for k in [MAIN, KEYPAD, multiply] {
        tap.push(record(k, KeyAction::Release));
        app.frame(if k == multiply { vec![] } else { up() });
    }
    let sent = app.take_sent();
    let released = |key| (KeyKind::Release, key, String::new());
    assert_eq!(
        keys_to(&sent, term(1)),
        [released(C5), released(KP5), released(kp_mul)]
    );
    assert_eq!(keys_to(&sent, term(2)), []);
    assert!(sent.iter().all(
        |m| !matches!(m, ClientMsg::Key {event,..} if event.mods != KeyMods::CAPS_LOCK.bits())
    ));
}
