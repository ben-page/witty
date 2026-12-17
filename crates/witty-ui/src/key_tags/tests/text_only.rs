//! Keypad `*`: egui reports it as `Text("*")` only, so its record is matched to that text.

use witty_protocol::KeyKind;

use super::*;

const KP_MULTIPLY: u32 = 63;

fn multiply(action: KeyAction, mods: KeyMods) -> KeyRecord {
    KeyRecord {
        key: KeypadKey::Multiply.into(),
        action,
        code: KP_MULTIPLY,
        mods,
    }
}

/// What `tag_text` should give for Keypad `*`.
fn text_keypad(kind: KeyKind, mods: KeyMods) -> TextKeypad {
    TextKeypad {
        key: KeypadKey::Multiply,
        kind,
        mods,
        release_first: false,
    }
}

impl Rig {
    fn releases(&mut self) -> Vec<KeypadKey> {
        let mut out = Vec::new();
        self.tagger.take_releases(&mut out);
        out
    }
}

#[test]
fn a_text_only_record_survives_a_later_match_until_it_ages_out() {
    let mut rig = Rig::new();
    rig.frame(&[pressed(KeypadKey::Multiply), pressed(KeypadKey::Kp4)]);
    assert_eq!(
        rig.tag(&press(Key::Num4)),
        Some(tag(KeypadKey::Kp4, KeyMods::NUM_LOCK))
    );
    assert_eq!(
        rig.pending(),
        [KeypadKey::Multiply],
        "a match skips a text-only record (`tag_text` matches it to its text)"
    );
    rig.frame(&[]);
    assert_eq!(rig.pending(), [KeypadKey::Multiply]);
    rig.frame(&[]);
    assert_eq!(rig.pending(), [], "it ages out like any record");
}

#[test]
fn keypad_keys_wait_for_text_as_their_egui_key_does_except_begin() {
    // Begin arrives as Num5, a text key, but KP_Begin types nothing: the only keypad key the router must not park.
    for k in KeypadKey::ALL {
        let Some(key) = predicted_key(k) else {
            assert!(keypad_types_text(k), "{k:?} arrives as its text");
            continue;
        };
        let expected = crate::input::may_type_text(key) && k != KeypadKey::Begin;
        assert_eq!(keypad_types_text(k), expected, "{k:?} as {key:?}");
    }
}

#[test]
fn every_keypad_key_arrives_as_a_key_or_as_its_text() {
    for k in KeypadKey::ALL {
        assert!(
            predicted_key(k).is_some() != keypad_text(k).is_some(),
            "{k:?}: exactly one of a key and a text"
        );
    }
    assert_eq!(keypad_text(KeypadKey::Multiply), Some("*"));
}

#[test]
fn keypad_multiply_text_is_a_press_then_repeats_while_held() {
    let mut rig = Rig::new();
    let alt = KeyMods::NUM_LOCK.union(KeyMods::ALT);
    rig.tap
        .set_mods(Some(KeyMods::NUM_LOCK.union(KeyMods::SUPER)));
    rig.frame(&[multiply(KeyAction::Press, alt)]);
    assert_eq!(
        rig.tagger.tag_text("*"),
        Some(text_keypad(KeyKind::Press, alt)),
        "a press carries its record's modifiers"
    );
    assert_eq!(
        rig.tagger.tag_text("*"),
        Some(text_keypad(
            KeyKind::Repeat,
            KeyMods::NUM_LOCK.union(KeyMods::SUPER)
        )),
        "a repeat carries the frame's"
    );
    rig.frame(&[]);
    rig.frame(&[]);
    assert_eq!(
        rig.tagger.tag_text("*").map(|t| t.kind),
        Some(KeyKind::Repeat),
        "held: no age limit"
    );
}

#[test]
fn other_text_takes_no_text_only_record() {
    let mut rig = Rig::new();
    rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
    assert_eq!(rig.tagger.tag_text("8"), None);
    assert_eq!(rig.tagger.tag_text("**"), None);
    assert_eq!(rig.pending(), [KeypadKey::Multiply]);
}

#[test]
fn text_takes_no_record_of_a_key_egui_reports() {
    let mut rig = Rig::new();
    rig.frame(&[pressed(KeypadKey::Kp5)]);
    assert_eq!(rig.tagger.tag_text("5"), None);
    assert_eq!(rig.pending(), [KeypadKey::Kp5]);
}

#[test]
fn a_text_only_record_two_frames_old_types_no_keypad_key() {
    let mut rig = Rig::new();
    rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
    rig.frame(&[]);
    rig.frame(&[]);
    assert_eq!(rig.tagger.tag_text("*"), None);
}

#[test]
fn a_text_only_record_matches_in_the_next_frame() {
    let mut rig = Rig::new();
    rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
    rig.frame(&[]);
    assert_eq!(
        rig.tagger.tag_text("*"),
        Some(text_keypad(KeyKind::Press, KeyMods::NUM_LOCK))
    );
}

#[test]
fn the_release_record_of_a_matched_press_is_handed_out_once() {
    let mut rig = Rig::new();
    rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
    rig.tagger.tag_text("*");
    assert_eq!(rig.releases(), [], "still held");
    rig.frame(&[multiply(KeyAction::Release, KeyMods::NUM_LOCK)]);
    assert_eq!(rig.releases(), [KeypadKey::Multiply]);
    assert_eq!(rig.releases(), []);
    rig.frame(&[multiply(KeyAction::Release, KeyMods::NUM_LOCK)]);
    assert_eq!(
        rig.releases(),
        [],
        "a second release record pairs with nothing"
    );
    assert_eq!(
        rig.tagger.tag_text("*"),
        None,
        "released: text is text again"
    );
}

#[test]
fn a_repeat_in_the_frame_its_release_is_drained_is_still_a_repeat() {
    // The frame's events came before the release record the frame drained.
    let mut rig = Rig::new();
    rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
    rig.tagger.tag_text("*");
    rig.frame(&[multiply(KeyAction::Release, KeyMods::NUM_LOCK)]);
    assert_eq!(
        rig.tagger.tag_text("*").map(|t| t.kind),
        Some(KeyKind::Repeat)
    );
    assert_eq!(rig.releases(), [KeypadKey::Multiply]);
}

#[test]
fn a_press_and_its_release_in_one_drain_press_and_release() {
    let mut rig = Rig::new();
    rig.frame(&[
        multiply(KeyAction::Press, KeyMods::NUM_LOCK),
        multiply(KeyAction::Release, KeyMods::NUM_LOCK),
    ]);
    assert_eq!(
        rig.tagger.tag_text("*"),
        Some(text_keypad(KeyKind::Press, KeyMods::NUM_LOCK))
    );
    assert_eq!(rig.releases(), [KeypadKey::Multiply]);
    rig.frame(&[]);
    assert_eq!(rig.tagger.tag_text("*"), None, "not held");
}

#[test]
fn a_release_record_with_no_matched_press_hands_out_nothing() {
    // Held when the keyboard entered the window, or a press whose text never reached the router.
    let mut rig = Rig::new();
    rig.frame(&[multiply(KeyAction::Release, KeyMods::NUM_LOCK)]);
    assert_eq!(rig.releases(), []);
    rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
    rig.frame(&[multiply(KeyAction::Release, KeyMods::NUM_LOCK)]);
    assert_eq!(rig.releases(), [], "its text has not come");
    rig.frame(&[]);
    rig.frame(&[]);
    assert_eq!(rig.tagger.tag_text("*"), None, "aged out");
    assert_eq!(rig.releases(), []);
}

#[test]
fn a_press_released_before_its_text_came_presses_and_releases() {
    // The records came a frame before egui's text, the release with them.
    let mut rig = Rig::new();
    rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
    rig.frame(&[multiply(KeyAction::Release, KeyMods::NUM_LOCK)]);
    assert_eq!(
        rig.tagger.tag_text("*").map(|t| t.kind),
        Some(KeyKind::Press)
    );
    assert_eq!(rig.releases(), [KeypadKey::Multiply]);
    rig.frame(&[]);
    assert_eq!(rig.tagger.tag_text("*"), None, "not held");
}

#[test]
fn a_release_record_of_a_key_egui_reports_is_not_handed_out() {
    let mut rig = Rig::new();
    rig.frame(&[pressed(KeypadKey::Kp1)]);
    rig.tag(&press(Key::Num1));
    rig.frame(&[record(
        KeypadKey::Kp1,
        KeyAction::Release,
        KeyMods::NUM_LOCK,
    )]);
    assert_eq!(rig.releases(), [], "egui reports that release itself");
}

#[test]
fn releases_not_taken_in_their_frame_are_dropped() {
    // A frame that routes no keys (a dialog open) takes none; a later frame must not send them.
    let mut rig = Rig::new();
    rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
    rig.tagger.tag_text("*");
    rig.frame(&[multiply(KeyAction::Release, KeyMods::NUM_LOCK)]);
    rig.frame(&[]);
    assert_eq!(rig.releases(), []);
}

#[test]
fn forget_drops_held_text_keys_and_their_releases() {
    let mut rig = Rig::new();
    rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
    rig.tagger.tag_text("*");
    rig.tagger.forget();
    assert_eq!(rig.tagger.tag_text("*"), None);
    rig.frame(&[multiply(KeyAction::Release, KeyMods::NUM_LOCK)]);
    assert_eq!(rig.releases(), []);
    rig.frame(&[
        multiply(KeyAction::Press, KeyMods::NUM_LOCK),
        multiply(KeyAction::Release, KeyMods::NUM_LOCK),
    ]);
    rig.tagger.tag_text("*");
    rig.tagger.forget();
    assert_eq!(rig.releases(), [], "a release waiting to be taken");
}

#[test]
fn text_only_frames_allocate_nothing_once_warm() {
    let mut rig = Rig::new();
    let mut out = Vec::with_capacity(MAX_KEY_RECORDS);
    let before = rig.tagger.capacities();
    let mut records = Vec::new();
    for _ in 0..MAX_KEY_RECORDS / 2 {
        records.push(multiply(KeyAction::Press, KeyMods::NUM_LOCK));
        records.push(multiply(KeyAction::Release, KeyMods::NUM_LOCK));
    }
    for _ in 0..10 {
        rig.frame(&records);
        for _ in 0..MAX_KEY_RECORDS / 2 {
            assert!(rig.tagger.tag_text("*").is_some());
        }
        out.clear();
        rig.tagger.take_releases(&mut out);
        // Held: the press matched in one frame, its release drained in a later one.
        rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
        rig.tagger.tag_text("*");
        rig.frame(&[multiply(KeyAction::Release, KeyMods::NUM_LOCK)]);
        out.clear();
        rig.tagger.take_releases(&mut out);
        assert_eq!(out, [KeypadKey::Multiply]);
    }
    assert_eq!(rig.tagger.capacities(), before);
    assert_eq!(out.capacity(), MAX_KEY_RECORDS);
}

#[test]
fn a_press_after_its_keys_release_in_one_drain_takes_the_release_first() {
    let mut rig = Rig::new();
    rig.frame(&[multiply(KeyAction::Press, KeyMods::NUM_LOCK)]);
    rig.tagger.tag_text("*");
    rig.frame(&[
        multiply(KeyAction::Release, KeyMods::NUM_LOCK),
        multiply(KeyAction::Press, KeyMods::NUM_LOCK),
    ]);
    assert_eq!(
        rig.tagger.tag_text("*"),
        Some(TextKeypad {
            release_first: true,
            ..text_keypad(KeyKind::Press, KeyMods::NUM_LOCK)
        })
    );
    assert_eq!(rig.releases(), [], "the release went with the press");
    rig.frame(&[multiply(KeyAction::Release, KeyMods::NUM_LOCK)]);
    assert_eq!(
        rig.releases(),
        [KeypadKey::Multiply],
        "the second press is held"
    );
}
