use super::*;

fn twin(key: KeypadKey, action: KeyAction, code: u32, mods: KeyMods) -> KeyRecord {
    KeyRecord {
        key: RecordedKey::MainTwin(key),
        action,
        code,
        mods,
    }
}

#[test]
fn a_main_twin_is_recorded_by_place() {
    let mut t = tracker(SHARED);
    // The shared keymap types `4` and `$` on this key; the record names its place, never the character.
    for (depressed, locked, mods) in [
        (0, 0, KeyMods::EMPTY),
        (0, MOD2, KeyMods::NUM_LOCK),
        (SHIFT, 0, KeyMods::SHIFT),
    ] {
        t.modifiers(depressed, 0, locked, 0);
        assert_eq!(
            t.key(MAIN_4, KeyAction::Press),
            Some(twin(KeypadKey::Kp4, KeyAction::Press, MAIN_4, mods))
        );
        assert_eq!(
            t.key(MAIN_4, KeyAction::Release),
            Some(twin(KeypadKey::Kp4, KeyAction::Release, MAIN_4, mods))
        );
    }
}

#[test]
fn a_key_with_no_twin_makes_no_record() {
    let mut t = tracker(SHARED);
    assert_eq!(t.key(A, KeyAction::Press), None);
    assert_eq!(t.key(A, KeyAction::Release), None);
}

#[test]
fn a_main_key_remapped_to_a_keypad_keysym_is_the_keypad_key() {
    needs_xkb();
    let text = std::str::from_utf8(SHARED).expect("the fixture is text");
    let remapped = text.replace(
        "key <AE04> { type = \"TWO_LEVEL\", [ 4, dollar ] };",
        "key <AE04> { [ KP_1 ] };",
    );
    assert_ne!(remapped, text, "the fixture line to remap was found");
    let mut t = tracker(remapped.as_bytes());
    assert_eq!(
        t.key(MAIN_4, KeyAction::Press),
        Some(rec(
            KeypadKey::Kp1,
            KeyAction::Press,
            MAIN_4,
            KeyMods::EMPTY
        ))
    );
    assert_eq!(
        t.key(MAIN_4, KeyAction::Release),
        Some(rec(
            KeypadKey::Kp1,
            KeyAction::Release,
            MAIN_4,
            KeyMods::EMPTY
        ))
    );
}

#[test]
fn a_repeated_press_makes_no_record() {
    let mut t = tracker(SHARED);
    t.modifiers(0, 0, MOD2, 0);
    for (code, key) in [
        (KP_4, RecordedKey::Keypad(KeypadKey::Kp4)),
        (MAIN_4, RecordedKey::MainTwin(KeypadKey::Kp4)),
    ] {
        assert!(t.key(code, KeyAction::Press).is_some(), "{key:?}");
        assert_eq!(t.key(code, KeyAction::Press), None, "{key:?} repeats");
        t.modifiers(SHIFT, 0, MOD2, 0);
        assert_eq!(
            t.key(code, KeyAction::Press),
            None,
            "{key:?} repeats, Shift"
        );
        t.modifiers(0, 0, MOD2, 0);
        assert_eq!(t.key(code, KeyAction::Release).map(|r| r.key), Some(key));
        assert!(
            t.key(code, KeyAction::Press).is_some(),
            "{key:?} after its release is a new press"
        );
        t.key(code, KeyAction::Release);
    }
}

#[test]
fn two_held_twins_are_two_records() {
    let mut t = tracker(SHARED);
    t.modifiers(0, 0, MOD2, 0);
    assert_eq!(
        t.key(MAIN_4, KeyAction::Press).map(|r| r.key),
        Some(RecordedKey::MainTwin(KeypadKey::Kp4))
    );
    assert_eq!(
        t.key(KP_4, KeyAction::Press).map(|r| r.key),
        Some(RecordedKey::Keypad(KeypadKey::Kp4))
    );
}
