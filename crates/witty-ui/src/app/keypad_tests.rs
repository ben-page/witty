//! Keypad keys reach the terminal as keypad keys (ADR-0033), through the real `ClientApp` with a `FakeTap`: a tagged
//! press goes by its keypad name, its repeat and release follow it, shortcuts still match egui's key, and a keypad
//! press a mode or a dialog takes still uses up its record.

use egui::{Event, ImeEvent, Key, Modifiers};
use witty_config::{Action, parse_chord};
use witty_platform::{KeyAction, KeyMods, KeyRecord, KeypadKey};
use witty_protocol::{ClientMsg, KeyCode, KeyKind, KeyName, OverviewRequest, Pos, TerminalId};

use super::test_support::{FrameIn, term};
use super::{ClientApp, Dialog};
use crate::key_mode::KeyMode;
use crate::key_tags::FakeTap;
use crate::overview::{GroupBy, KeyboardAt, Row};
use crate::select_mode::SelectMode;
use crate::test_events::{key_event, text};

/// A press of `k` typing `t`, then its release, in one frame (so egui calls the next press a first press).
fn typing(k: Key, t: &str) -> Vec<Event> {
    vec![
        key_event(k, true, false, Modifiers::NONE),
        text(t),
        key_event(k, false, false, Modifiers::NONE),
    ]
}

fn record(key: KeypadKey, code: u32) -> KeyRecord {
    KeyRecord {
        key: key.into(),
        action: KeyAction::Press,
        code,
        mods: KeyMods::NUM_LOCK,
    }
}

const KP4: u32 = 83;
const KP5: u32 = 84;

/// The key events that reached terminal `to`: kind, key and text.
pub(super) fn keys_to(sent: &[ClientMsg], to: TerminalId) -> Vec<(KeyKind, KeyCode, String)> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Key { term, event } if *term == to => {
                Some((event.kind, event.key, event.text.to_string()))
            }
            _ => None,
        })
        .collect()
}

fn press(code: KeyCode, text: &str) -> (KeyKind, KeyCode, String) {
    (KeyKind::Press, code, text.to_owned())
}

#[test]
fn a_keypad_press_reaches_the_terminal_as_a_keypad_key() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(record(KeypadKey::Kp5, KP5));
    app.frame(vec![
        key_event(Key::Num5, true, false, Modifiers::NONE),
        text("5"),
    ]);
    assert_eq!(
        keys_to(&app.take_sent(), term(1)),
        [press(KeyCode::Named(KeyName::Kp5), "5")]
    );
}

#[test]
fn without_a_tap_a_keypad_press_is_the_main_row_key() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.frame(vec![
        key_event(Key::Num5, true, false, Modifiers::NONE),
        text("5"),
    ]);
    assert_eq!(
        keys_to(&app.take_sent(), term(1)),
        [press(KeyCode::Char('5'), "5")]
    );
}

#[test]
fn a_keypad_repeat_and_release_name_the_keypad_key() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    let kp5 = KeyCode::Named(KeyName::Kp5);
    tap.push(record(KeypadKey::Kp5, KP5));
    app.frame(vec![
        key_event(Key::Num5, true, false, Modifiers::NONE),
        text("5"),
    ]);
    app.frame(vec![
        key_event(Key::Num5, true, true, Modifiers::NONE),
        text("5"),
    ]);
    app.frame(vec![key_event(Key::Num5, false, false, Modifiers::NONE)]);
    assert_eq!(
        keys_to(&app.take_sent(), term(1)),
        [
            press(kp5, "5"),
            (KeyKind::Repeat, kp5, "5".to_owned()),
            (KeyKind::Release, kp5, String::new()),
        ]
    );
}

#[test]
fn keypad_begin_reaches_the_terminal() {
    // KP_Begin (Keypad 5, Num Lock off) arrives as egui's Num5 and types no text.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    let begin = KeyCode::Named(KeyName::KpBegin);
    tap.push(KeyRecord {
        mods: KeyMods::EMPTY,
        ..record(KeypadKey::Begin, KP5)
    });
    app.frame(vec![key_event(Key::Num5, true, false, Modifiers::NONE)]);
    app.frame(vec![key_event(Key::Num5, false, false, Modifiers::NONE)]);
    assert_eq!(
        keys_to(&app.take_sent(), term(1)),
        [press(begin, ""), (KeyKind::Release, begin, String::new())]
    );
}

#[test]
fn keypad_multiply_tapped_while_keypad_begin_repeats_types_its_star() {
    // KP_Begin held (its repeats are egui's Num5, untagged) and Keypad `*` tapped in the same frame: the `*` follows
    // a repeat of a key that types nothing, so it is the `*` key's own text.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    let begin = KeyCode::Named(KeyName::KpBegin);
    tap.push(KeyRecord {
        mods: KeyMods::EMPTY,
        ..record(KeypadKey::Begin, KP5)
    });
    app.frame(vec![key_event(Key::Num5, true, false, Modifiers::NONE)]);
    tap.push(multiply(KeyAction::Press));
    tap.push(multiply(KeyAction::Release));
    app.frame(vec![
        key_event(Key::Num5, true, true, Modifiers::NONE),
        text("*"),
    ]);
    assert_eq!(
        keys_to(&app.take_sent(), term(1)),
        [
            press(begin, ""),
            (KeyKind::Repeat, begin, String::new()),
            press(KP_MUL, "*"),
            (KeyKind::Release, KP_MUL, String::new()),
        ]
    );
}

#[test]
fn keypad_multiply_tapped_with_alt_while_keypad_begin_repeats_goes_with_alt() {
    // The same frames with Alt held on the repeat and in the tap's record: the `*` still follows a repeat of a key
    // that types nothing, so it is the `*` key's own text, and it carries Alt's bit.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    let begin = KeyCode::Named(KeyName::KpBegin);
    tap.push(KeyRecord {
        mods: KeyMods::ALT,
        ..record(KeypadKey::Begin, KP5)
    });
    app.frame(vec![key_event(Key::Num5, true, false, Modifiers::ALT)]);
    tap.push(KeyRecord {
        mods: KeyMods::ALT.union(KeyMods::NUM_LOCK),
        ..multiply(KeyAction::Press)
    });
    tap.push(KeyRecord {
        mods: KeyMods::ALT.union(KeyMods::NUM_LOCK),
        ..multiply(KeyAction::Release)
    });
    app.frame(vec![
        key_event(Key::Num5, true, true, Modifiers::ALT),
        text("*"),
    ]);
    let sent = app.take_sent();
    assert_eq!(
        keys_to(&sent, term(1)),
        [
            press(begin, ""),
            (KeyKind::Repeat, begin, String::new()),
            press(KP_MUL, "*"),
            (KeyKind::Release, KP_MUL, String::new()),
        ]
    );
    let alt_num = KeyMods::ALT.union(KeyMods::NUM_LOCK).bits();
    assert_eq!(
        mods_to(&sent, term(1))
            .into_iter()
            .filter(|(kind, key, _)| *kind == KeyKind::Press && *key == KP_MUL)
            .collect::<Vec<_>>(),
        [(KeyKind::Press, KP_MUL, alt_num)]
    );
}

#[test]
fn a_text_no_record_matches_after_a_keypad_begin_repeat_is_typed() {
    // The same repeat, then a `Text("x")` that no record matches: typed as bare text.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(KeyRecord {
        mods: KeyMods::ALT,
        ..record(KeypadKey::Begin, KP5)
    });
    app.frame(vec![key_event(Key::Num5, true, false, Modifiers::ALT)]);
    app.frame(vec![
        key_event(Key::Num5, true, true, Modifiers::ALT),
        text("x"),
    ]);
    assert_eq!(texts_to(&app.take_sent(), term(1)), ["x".to_owned()]);
}

#[test]
fn keypad_enter_still_fires_a_binding_on_enter() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.bindings
        .push((parse_chord("enter").expect("valid chord"), Action::Find));
    tap.push(record(KeypadKey::Enter, 104));
    app.frame(vec![
        key_event(Key::Enter, true, false, Modifiers::NONE),
        key_event(Key::Enter, false, false, Modifiers::NONE),
    ]);
    assert!(
        app.mode.search().is_some(),
        "the binding opened the search bar"
    );
    assert_eq!(keys_to(&app.take_sent(), term(1)), []);
}

/// Turns on, or off, something that takes a keypad press before the key router.
type Toggle = fn(&mut ClientApp);

#[test]
fn keys_a_mode_takes_still_consume_their_records() {
    let cases: [(&str, Toggle, Toggle); 6] = [
        (
            "search bar",
            |a| a.open_search(term(1)),
            ClientApp::end_mode,
        ),
        (
            "select mode",
            |a| a.enter_mode(KeyMode::Select(SelectMode::new(term(1), Pos::default()))),
            ClientApp::end_mode,
        ),
        (
            "menu mode",
            ClientApp::toggle_menu_mode,
            ClientApp::end_mode,
        ),
        (
            "preedit",
            |a| {
                a.frame(vec![Event::Ime(ImeEvent::Preedit {
                    text: "n".to_owned(),
                    active_range_chars: None,
                })]);
            },
            // Ended without a frame between: a frame there would age the record out and hide a leak.
            |a| {
                a.ime.end();
            },
        ),
        (
            "dialog",
            |a| assert!(a.open_dialog(Dialog::About)),
            ClientApp::close_dialog,
        ),
        (
            "Overview",
            |a| a.open_overview(OverviewRequest::Show),
            ClientApp::close_overview,
        ),
    ];
    let main_row_4 = [
        press(KeyCode::Char('4'), "4"),
        (KeyKind::Release, KeyCode::Char('4'), String::new()),
    ];
    let mut wrong = Vec::new();
    for (why, turn_on, turn_off) in cases {
        let tap = FakeTap::default();
        let mut app = ClientApp::with_key_tap(&tap);
        turn_on(&mut app);
        tap.push(record(KeypadKey::Kp4, KP4));
        app.frame(typing(Key::Num4, "4"));
        let taken = keys_to(&app.take_sent(), term(1));
        turn_off(&mut app);
        app.take_sent();
        app.frame(typing(Key::Num4, "4"));
        let after = keys_to(&app.take_sent(), term(1));
        if !taken.is_empty() || after != main_row_4 {
            wrong.push(format!("{why}: took {taken:?}, then {after:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_record_from_before_the_window_lost_focus_tags_no_later_press() {
    // Drained in a frame the window lacks the keyboard: no press after the focus change may claim it.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(record(KeypadKey::Kp4, KP4));
    app.frame(FrameIn::new(Vec::new()).focused(false));
    app.take_sent();
    app.frame(typing(Key::Num4, "4"));
    assert_eq!(
        keys_to(&app.take_sent(), term(1))[..1],
        [press(KeyCode::Char('4'), "4")]
    );
}

#[test]
fn a_record_queued_while_the_window_was_hidden_tags_no_press_when_focus_returns() {
    // Queued before the focus left, drained only in the frame it came back (hidden windows draw no frame).
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(record(KeypadKey::Kp4, KP4));
    app.frame(FrameIn::idle().focused(false).hidden());
    app.frame(FrameIn::idle().focused(true).hidden());
    app.take_sent();
    app.frame(typing(Key::Num4, "4"));
    assert_eq!(
        keys_to(&app.take_sent(), term(1))[..1],
        [press(KeyCode::Char('4'), "4")]
    );
}

#[test]
fn a_record_drained_before_the_window_lost_focus_tags_no_press_after_it() {
    // The window losing focus between the frames: the record waits a frame for its press, focus leaves and comes
    // back, and a main-row 4 then is the main-row key.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(record(KeypadKey::Kp4, KP4));
    app.frame(Vec::new());
    app.frame(FrameIn::idle().focused(false));
    app.frame(FrameIn::idle().focused(true));
    app.take_sent();
    app.frame(typing(Key::Num4, "4"));
    assert_eq!(
        keys_to(&app.take_sent(), term(1))[..1],
        [press(KeyCode::Char('4'), "4")]
    );
}

#[test]
fn a_keypad_release_after_the_keyboard_moves_reaches_no_terminal() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.frame(FrameIn::idle().focused(true));
    tap.push(record(KeypadKey::Kp5, KP5));
    app.frame(vec![
        key_event(Key::Num5, true, false, Modifiers::NONE),
        text("5"),
    ]);
    assert_eq!(
        keys_to(&app.take_sent(), term(1)),
        [press(KeyCode::Named(KeyName::Kp5), "5")]
    );
    app.focus(term(2));
    app.frame(FrameIn::idle().focused(true));
    app.take_sent();
    app.frame(vec![key_event(Key::Num5, false, false, Modifiers::NONE)]);
    let sent = app.take_sent();
    assert_eq!(keys_to(&sent, term(1)), []);
    assert_eq!(keys_to(&sent, term(2)), []);
}

/// The Overview open with terminal 1 selected and the keyboard in its preview.
pub(super) fn in_the_overview_preview(app: &mut ClientApp) {
    app.open_overview(OverviewRequest::Show);
    let view = super::overview_tests::witty_view(app);
    app.overview_view(view);
    let ov = app.overview.as_mut().expect("open");
    // Grouped by workspace every terminal has a row.
    ov.set_group(GroupBy::Workspace);
    app.refresh_overview();
    let ov = app.overview.as_mut().expect("open");
    let row = ov
        .rows()
        .iter()
        .position(|r| matches!(r, Row::Terminal { id, .. } if *id == term(1)))
        .expect("terminal 1's row");
    ov.select(row);
    super::overview_tests::move_keyboard(app, KeyboardAt::Preview);
    app.take_sent();
}

#[test]
fn a_keypad_press_typed_in_the_overview_preview_reaches_its_terminal_as_the_keypad_key() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    in_the_overview_preview(&mut app);
    tap.push(record(KeypadKey::Kp5, KP5));
    app.frame(vec![
        key_event(Key::Num5, true, false, Modifiers::NONE),
        text("5"),
    ]);
    assert_eq!(
        keys_to(&app.take_sent(), term(1)),
        [press(KeyCode::Named(KeyName::Kp5), "5")]
    );
}

// The platform's modifiers: Super, Hyper, Meta, Caps Lock and Num Lock join egui's Shift, Alt and Ctrl.

/// The key events that reached terminal `to`: kind, key and modifier bits.
fn mods_to(sent: &[ClientMsg], to: TerminalId) -> Vec<(KeyKind, KeyCode, u8)> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Key { term, event } if *term == to => {
                Some((event.kind, event.key, event.mods))
            }
            _ => None,
        })
        .collect()
}

fn texts_to(sent: &[ClientMsg], to: TerminalId) -> Vec<String> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Text { term, text } if *term == to => Some(text.to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_key_with_super_held_carries_the_super_bit() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.set_mods(Some(KeyMods::SUPER));
    app.frame(vec![
        key_event(Key::A, true, false, Modifiers::NONE),
        text("a"),
    ]);
    assert_eq!(
        mods_to(&app.take_sent(), term(1)),
        [(KeyKind::Press, KeyCode::Char('a'), 8)]
    );
}

#[test]
fn hyper_and_meta_join_egui_bits() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.set_mods(Some(KeyMods::HYPER.union(KeyMods::META)));
    app.frame(vec![
        key_event(Key::A, true, false, Modifiers::SHIFT),
        text("A"),
    ]);
    assert_eq!(
        mods_to(&app.take_sent(), term(1)),
        [(KeyKind::Press, KeyCode::Char('a'), 1 | 16 | 32)]
    );
}

#[test]
fn caps_lock_on_sets_bit_64() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.set_mods(Some(KeyMods::CAPS_LOCK));
    app.frame(vec![
        key_event(Key::A, true, false, Modifiers::NONE),
        text("A"),
    ]);
    assert_eq!(
        mods_to(&app.take_sent(), term(1)),
        [(KeyKind::Press, KeyCode::Char('a'), 64)]
    );
}

#[test]
fn num_lock_on_sets_bit_128_on_a_keypad_digit() {
    // The record's set, not the frame's: the record says Num Lock was on when the key went down.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.set_mods(Some(KeyMods::SUPER));
    tap.push(record(KeypadKey::Kp5, KP5));
    app.frame(vec![
        key_event(Key::Num5, true, false, Modifiers::NONE),
        text("5"),
    ]);
    // And the other way: the frame says Num Lock, the record does not.
    tap.set_mods(Some(KeyMods::NUM_LOCK));
    tap.push(KeyRecord {
        mods: KeyMods::EMPTY,
        ..record(KeypadKey::Kp6, 85)
    });
    app.frame(vec![
        key_event(Key::Num6, true, false, Modifiers::NONE),
        text("6"),
    ]);
    assert_eq!(
        mods_to(&app.take_sent(), term(1)),
        [
            (KeyKind::Press, KeyCode::Named(KeyName::Kp5), 128),
            (KeyKind::Press, KeyCode::Named(KeyName::Kp6), 0),
        ]
    );
}

#[test]
fn without_a_tap_the_mods_are_egui_bits_only() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.frame(vec![
        key_event(Key::A, true, false, Modifiers::SHIFT),
        text("A"),
        key_event(Key::ArrowUp, true, false, Modifiers::CTRL | Modifiers::ALT),
    ]);
    assert_eq!(
        mods_to(&app.take_sent(), term(1)),
        [
            (KeyKind::Press, KeyCode::Char('a'), 1),
            (KeyKind::Press, KeyCode::Named(KeyName::Up), 2 | 4),
        ]
    );
}

#[test]
fn the_taps_shift_alt_and_ctrl_never_replace_egui_bits() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.set_mods(Some(
        KeyMods::SHIFT.union(KeyMods::CTRL).union(KeyMods::SUPER),
    ));
    tap.push(KeyRecord {
        mods: KeyMods::ALT.union(KeyMods::NUM_LOCK),
        ..record(KeypadKey::Kp5, KP5)
    });
    app.frame(vec![
        key_event(Key::Num5, true, false, Modifiers::NONE),
        text("5"),
        key_event(Key::A, true, false, Modifiers::ALT),
        text("a"),
    ]);
    assert_eq!(
        mods_to(&app.take_sent(), term(1)),
        [
            (KeyKind::Press, KeyCode::Named(KeyName::Kp5), 128),
            (KeyKind::Press, KeyCode::Char('a'), 2 | 8),
        ]
    );
}

#[test]
fn a_release_carries_the_mods_of_its_frame() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.set_mods(Some(KeyMods::EMPTY));
    app.frame(vec![
        key_event(Key::A, true, false, Modifiers::NONE),
        text("a"),
    ]);
    tap.set_mods(Some(KeyMods::SUPER));
    app.frame(vec![
        key_event(Key::A, true, true, Modifiers::NONE),
        text("a"),
    ]);
    tap.set_mods(Some(KeyMods::SUPER.union(KeyMods::CAPS_LOCK)));
    app.frame(vec![key_event(Key::A, false, false, Modifiers::NONE)]);
    assert_eq!(
        mods_to(&app.take_sent(), term(1)),
        [
            (KeyKind::Press, KeyCode::Char('a'), 0),
            (KeyKind::Repeat, KeyCode::Char('a'), 8),
            (KeyKind::Release, KeyCode::Char('a'), 8 | 64),
        ]
    );
}

#[test]
fn a_keypad_repeat_carries_the_mods_of_its_frame() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.set_mods(Some(KeyMods::EMPTY));
    tap.push(record(KeypadKey::Kp5, KP5));
    app.frame(vec![
        key_event(Key::Num5, true, false, Modifiers::NONE),
        text("5"),
    ]);
    app.frame(vec![
        key_event(Key::Num5, true, true, Modifiers::NONE),
        text("5"),
    ]);
    let kp5 = KeyCode::Named(KeyName::Kp5);
    assert_eq!(
        mods_to(&app.take_sent(), term(1)),
        [(KeyKind::Press, kp5, 128), (KeyKind::Repeat, kp5, 0)]
    );
}

// Keypad `*`: egui reports it as `Text("*")` only.

const KP_MULTIPLY: u32 = 63;

fn multiply(action: KeyAction) -> KeyRecord {
    KeyRecord {
        key: KeypadKey::Multiply.into(),
        action,
        code: KP_MULTIPLY,
        mods: KeyMods::NUM_LOCK,
    }
}

const KP_MUL: KeyCode = KeyCode::Named(KeyName::KpMultiply);

#[test]
fn keypad_multiply_types_as_a_keypad_key() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(multiply(KeyAction::Press));
    app.frame(vec![text("*")]);
    let sent = app.take_sent();
    assert_eq!(keys_to(&sent, term(1)), [press(KP_MUL, "*")]);
    assert_eq!(mods_to(&sent, term(1)), [(KeyKind::Press, KP_MUL, 128)]);
    assert_eq!(texts_to(&sent, term(1)), Vec::<String>::new());
}

#[test]
fn holding_keypad_multiply_repeats_it() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(multiply(KeyAction::Press));
    app.frame(vec![text("*")]);
    app.frame(Vec::new());
    app.frame(Vec::new());
    tap.set_mods(Some(KeyMods::NUM_LOCK.union(KeyMods::SUPER)));
    app.frame(vec![text("*"), text("*")]);
    let sent = app.take_sent();
    assert_eq!(
        keys_to(&sent, term(1)),
        [
            press(KP_MUL, "*"),
            (KeyKind::Repeat, KP_MUL, "*".to_owned()),
            (KeyKind::Repeat, KP_MUL, "*".to_owned()),
        ]
    );
    assert_eq!(
        mods_to(&sent, term(1))[1],
        (KeyKind::Repeat, KP_MUL, 128 | 8),
        "a repeat carries the frame's modifiers"
    );
}

#[test]
fn keypad_multiply_release_is_sent_once() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(multiply(KeyAction::Press));
    app.frame(vec![text("*")]);
    tap.push(multiply(KeyAction::Release));
    app.frame(Vec::new());
    tap.push(multiply(KeyAction::Release));
    app.frame(Vec::new());
    app.frame(vec![text("*")]);
    let sent = app.take_sent();
    assert_eq!(
        keys_to(&sent, term(1)),
        [
            press(KP_MUL, "*"),
            (KeyKind::Release, KP_MUL, String::new()),
        ]
    );
    assert_eq!(
        texts_to(&sent, term(1)),
        ["*"],
        "released: text is text again"
    );
}

#[test]
fn a_keypad_multiply_tap_in_one_frame_is_pressed_and_released() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(multiply(KeyAction::Press));
    tap.push(multiply(KeyAction::Release));
    app.frame(vec![text("*")]);
    assert_eq!(
        keys_to(&app.take_sent(), term(1)),
        [
            press(KP_MUL, "*"),
            (KeyKind::Release, KP_MUL, String::new()),
        ]
    );
}

#[test]
fn shift_8_stays_the_main_row_key_typing_a_star() {
    // With no record, and with a keypad `*` record waiting: the `*` is Shift+8's text, not a bare text.
    for pending in [false, true] {
        let tap = FakeTap::default();
        let mut app = ClientApp::with_key_tap(&tap);
        if pending {
            tap.push(multiply(KeyAction::Press));
        }
        app.frame(vec![
            key_event(Key::Num8, true, false, Modifiers::SHIFT),
            text("*"),
        ]);
        let sent = app.take_sent();
        assert_eq!(
            keys_to(&sent, term(1)),
            [press(KeyCode::Char('8'), "*")],
            "record waiting: {pending}"
        );
        assert_eq!(mods_to(&sent, term(1))[0].2, 1);
    }
}

#[test]
fn a_keypad_multiply_a_mode_takes_uses_up_its_record() {
    // The search bar takes a Keypad `*` tap. Its record goes with the text it tagged: once the bar closes, a bare
    // `*` (a Compose result) in the next frame is text, not a second Keypad `*`.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.open_search(term(1));
    app.frame(Vec::new());
    tap.push(multiply(KeyAction::Press));
    tap.push(multiply(KeyAction::Release));
    app.frame(vec![text("*")]);
    assert_eq!(
        app.mode.search().map(crate::search::SearchBar::query),
        Some("*")
    );
    app.end_mode();
    app.take_sent();
    app.frame(vec![text("*")]);
    let sent = app.take_sent();
    assert_eq!(keys_to(&sent, term(1)), []);
    assert_eq!(texts_to(&sent, term(1)), ["*"]);
}

#[test]
fn a_bare_star_with_no_record_stays_text() {
    // A compose result, or an input method's commit, types `*` with no key behind it.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.frame(vec![text("*")]);
    app.frame(vec![Event::Ime(ImeEvent::Commit("*".to_owned()))]);
    let sent = app.take_sent();
    assert_eq!(keys_to(&sent, term(1)), []);
    assert_eq!(texts_to(&sent, term(1)), ["*", "*"]);
}

#[test]
fn a_keypad_multiply_record_two_frames_old_types_text() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(multiply(KeyAction::Press));
    app.frame(Vec::new());
    app.frame(Vec::new());
    app.frame(vec![text("*")]);
    let sent = app.take_sent();
    assert_eq!(keys_to(&sent, term(1)), []);
    assert_eq!(texts_to(&sent, term(1)), ["*"]);
}

#[test]
fn a_release_record_whose_press_a_shortcut_took_sends_nothing() {
    // The `*` a shortcut's press swallowed never reached the terminal, so its record's release must not either.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.bindings
        .push((parse_chord("shift+8").expect("valid chord"), Action::NewTab));
    app.take_sent();
    tap.push(multiply(KeyAction::Press));
    app.frame(vec![
        key_event(Key::Num8, true, false, Modifiers::SHIFT),
        text("*"),
    ]);
    assert!(
        app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Launch { .. })),
        "the binding fired"
    );
    tap.push(multiply(KeyAction::Release));
    app.frame(Vec::new());
    let sent = app.take_sent();
    assert_eq!(keys_to(&sent, term(1)), []);
    assert_eq!(texts_to(&sent, term(1)), Vec::<String>::new());
}

#[test]
fn a_keypad_release_record_of_a_shortcuts_key_sends_nothing() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.bindings
        .push((parse_chord("enter").expect("valid chord"), Action::NewTab));
    tap.push(record(KeypadKey::Enter, 104));
    app.frame(vec![key_event(Key::Enter, true, false, Modifiers::NONE)]);
    tap.push(KeyRecord {
        action: KeyAction::Release,
        ..record(KeypadKey::Enter, 104)
    });
    app.frame(vec![key_event(Key::Enter, false, false, Modifiers::NONE)]);
    assert_eq!(keys_to(&app.take_sent(), term(1)), []);
}

#[test]
fn a_keypad_multiply_release_after_the_keyboard_moves_reaches_no_terminal() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.frame(FrameIn::idle().focused(true));
    tap.push(multiply(KeyAction::Press));
    app.frame(vec![text("*")]);
    assert_eq!(keys_to(&app.take_sent(), term(1)), [press(KP_MUL, "*")]);
    app.focus(term(2));
    app.frame(FrameIn::idle().focused(true));
    app.take_sent();
    tap.push(multiply(KeyAction::Release));
    app.frame(Vec::new());
    let sent = app.take_sent();
    assert_eq!(keys_to(&sent, term(1)), []);
    assert_eq!(keys_to(&sent, term(2)), []);
}

#[test]
fn the_overview_preview_gets_the_platform_bits_and_keypad_multiply() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    in_the_overview_preview(&mut app);
    tap.set_mods(Some(KeyMods::SUPER));
    tap.push(multiply(KeyAction::Press));
    app.frame(vec![
        key_event(Key::A, true, false, Modifiers::NONE),
        text("a"),
        text("*"),
    ]);
    tap.push(multiply(KeyAction::Release));
    app.frame(vec![key_event(Key::A, false, false, Modifiers::NONE)]);
    assert_eq!(
        mods_to(&app.take_sent(), term(1)),
        [
            (KeyKind::Press, KeyCode::Char('a'), 8),
            (KeyKind::Press, KP_MUL, 128),
            (KeyKind::Release, KeyCode::Char('a'), 8),
            (KeyKind::Release, KP_MUL, 8),
        ]
    );
}

#[test]
fn a_fast_double_tap_of_keypad_multiply_releases_before_it_presses_again() {
    // The first release and the second press drain in the frame of the second press's text.
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(multiply(KeyAction::Press));
    app.frame(vec![text("*")]);
    tap.push(multiply(KeyAction::Release));
    tap.push(multiply(KeyAction::Press));
    app.frame(vec![text("*")]);
    tap.push(multiply(KeyAction::Release));
    app.frame(Vec::new());
    let release = (KeyKind::Release, KP_MUL, String::new());
    assert_eq!(
        keys_to(&app.take_sent(), term(1)),
        [
            press(KP_MUL, "*"),
            release.clone(),
            press(KP_MUL, "*"),
            release,
        ]
    );
}

#[test]
fn two_taps_of_keypad_multiply_in_one_frame_press_and_release_in_turn() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    for _ in 0..2 {
        tap.push(multiply(KeyAction::Press));
        tap.push(multiply(KeyAction::Release));
    }
    app.frame(vec![text("*"), text("*")]);
    let release = (KeyKind::Release, KP_MUL, String::new());
    assert_eq!(
        keys_to(&app.take_sent(), term(1)),
        [
            press(KP_MUL, "*"),
            release.clone(),
            press(KP_MUL, "*"),
            release,
        ]
    );
}
