//! The app feeds the key tagger every frame (ADR-0033): each event of a frame is tagged once, whichever path takes
//! the frame, and losing the window's focus drops what is pending.

use egui::{Event, Key, Modifiers};
use witty_config::{Action, parse_chord};
use witty_platform::{KeyAction, KeyMods, KeyRecord, KeypadKey, RecordedKey};
use witty_protocol::OverviewRequest;

use super::test_support::FrameIn;
use super::{ClientApp, Dialog};
use crate::key_tags::{FakeTap, KeyTag};
use crate::test_events::{key_event, press};

/// A press and its release in one frame, so egui calls the next press a first press, not a repeat.
fn tap_key(k: Key) -> Vec<Event> {
    vec![press(k), key_event(k, false, false, Modifiers::NONE)]
}

const KP4: KeyRecord = KeyRecord {
    key: RecordedKey::Keypad(KeypadKey::Kp4),
    action: KeyAction::Press,
    code: 83,
    mods: KeyMods::NUM_LOCK,
};

const KP4_TAG: Option<KeyTag> = Some(KeyTag {
    key: RecordedKey::Keypad(KeypadKey::Kp4),
    code: 83,
    mods: KeyMods::NUM_LOCK,
});

#[test]
fn a_keypad_press_is_tagged_in_its_frame() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(KP4);
    app.frame(vec![
        press(Key::Num4),
        Event::Text("4".into()),
        key_event(Key::Num4, false, false, Modifiers::NONE),
    ]);
    assert_eq!(app.tags, [KP4_TAG, None, None]);
}

#[test]
fn a_dialog_frame_consumes_its_keypad_record() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.open_dialog(Dialog::About);
    tap.push(KP4);
    app.frame(tap_key(Key::Num4));
    assert_eq!(app.tags, [KP4_TAG, None]);
    app.close_dialog();
    app.frame(tap_key(Key::Num4));
    assert_eq!(app.tags, [None, None], "the dialog's press took the record");
}

#[test]
fn an_overview_frame_consumes_its_keypad_record() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.open_overview(OverviewRequest::Show);
    tap.push(KP4);
    app.frame(vec![press(Key::Num4)]);
    assert!(app.overview.is_some());
    assert_eq!(app.tags, [KP4_TAG]);
}

#[test]
fn a_dialog_opened_mid_frame_still_tags_the_rest_of_the_frame() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    app.bindings.push((
        parse_chord("ctrl+shift+p").expect("valid chord"),
        Action::CommandPalette,
    ));
    tap.push(KP4);
    app.frame(vec![
        key_event(Key::P, true, false, Modifiers::CTRL | Modifiers::SHIFT),
        press(Key::Num4),
    ]);
    assert!(app.dialog.is_open(), "the chord opened the palette");
    assert_eq!(app.tags, [None, KP4_TAG]);
}

#[test]
fn losing_the_windows_focus_forgets_pending_records() {
    let tap = FakeTap::default();
    let mut app = ClientApp::with_key_tap(&tap);
    tap.push(KP4);
    app.frame(FrameIn::idle().focused(true));
    app.frame(tap_key(Key::Num4));
    assert_eq!(
        app.tags,
        [KP4_TAG, None],
        "a focused window keeps it a frame"
    );

    tap.push(KP4);
    app.frame(FrameIn::idle().focused(false));
    app.frame(tap_key(Key::Num4));
    assert_eq!(app.tags, [None, None]);
}
