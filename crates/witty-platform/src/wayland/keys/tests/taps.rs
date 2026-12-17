use super::*;

/// Key taps with one focused keyboard per seat, each on the shared keymap.
fn taps(seats: &[u32]) -> KeyTaps {
    needs_xkb();
    let mut taps = KeyTaps::default();
    for &seat in seats {
        taps.keymap(seat, SHARED);
        taps.enter(seat);
    }
    taps
}

#[test]
fn the_record_queue_keeps_the_newest() {
    let mut taps = taps(&[SEAT_A]);
    taps.modifiers(SEAT_A, 0, 0, MOD2, 0);
    let codes = [KP_4, KP_5, KP_ADD, KP_MULTIPLY, KP_ENTER, KP_DECIMAL];
    // Each press is followed by the release of its code, so every release has a recorded press.
    let events: Vec<(u32, KeyAction)> = (0..=MAX_KEY_RECORDS)
        .map(|i| {
            let code = codes[(i / 2) % codes.len()];
            let action = if i % 2 == 1 {
                KeyAction::Release
            } else {
                KeyAction::Press
            };
            (code, action)
        })
        .collect();
    assert_eq!(events.len(), 65);
    for &(code, action) in &events {
        taps.key(SEAT_A, code, action);
    }
    let mut out = Vec::new();
    taps.drain(&mut out);
    let got: Vec<(u32, KeyAction)> = out.iter().map(|r| (r.code, r.action)).collect();
    assert_eq!(got, events[1..], "the oldest record is dropped");

    // A non-keypad key makes no record, so it never pushes a record out.
    taps.key(SEAT_A, A, KeyAction::Press);
    taps.drain(&mut out);
    assert_eq!(out.len(), MAX_KEY_RECORDS, "nothing new");
}

#[test]
fn a_release_on_another_keyboard_makes_no_record() {
    let mut taps = taps(&[SEAT_A, SEAT_B]);
    taps.modifiers(SEAT_A, 0, 0, MOD2, 0);
    taps.modifiers(SEAT_B, 0, 0, MOD2, 0);
    taps.key(SEAT_A, KP_4, KeyAction::Press);
    taps.key(SEAT_B, KP_4, KeyAction::Release);
    let mut out = Vec::new();
    taps.drain(&mut out);
    assert_eq!(
        out,
        [rec(
            KeypadKey::Kp4,
            KeyAction::Press,
            KP_4,
            KeyMods::NUM_LOCK
        )],
        "only A's press"
    );
}

#[test]
fn the_mods_are_the_last_typing_keyboards() {
    let mut taps = taps(&[SEAT_A, SEAT_B]);
    taps.modifiers(SEAT_A, MOD4, 0, 0, 0);
    assert_eq!(taps.mods_now(), Some(KeyMods::SUPER), "A's modifiers");
    taps.modifiers(SEAT_B, MOD1, 0, 0, 0);
    assert_eq!(
        taps.mods_now(),
        Some(KeyMods::ALT),
        "B's modifiers came last"
    );
    taps.key(SEAT_A, A, KeyAction::Press);
    assert_eq!(
        taps.mods_now(),
        Some(KeyMods::SUPER),
        "A typed last, with any key"
    );

    // Adversarial: the last typing keyboard leaves; the other still focuses our surface.
    taps.leave(SEAT_A);
    assert_eq!(taps.mods_now(), Some(KeyMods::ALT), "A left: B's");
    taps.modifiers(SEAT_A, MOD4 | MOD1, 0, 0, 0);
    assert_eq!(
        taps.mods_now(),
        Some(KeyMods::ALT),
        "A's events outside our focus do not count"
    );
    taps.leave(SEAT_B);
    assert_eq!(taps.mods_now(), None, "no keyboard focuses our surface");

    // The last typing keyboard's tap goes off.
    taps.enter(SEAT_B);
    taps.modifiers(SEAT_B, MOD1, 0, 0, 0);
    taps.keymap(SEAT_B, b"");
    assert_eq!(taps.mods_now(), None, "B's tap is off");
    taps.forget(SEAT_B);
    assert_eq!(taps.mods_now(), None, "B is gone");
}

#[test]
fn records_from_every_keyboard_share_one_queue_in_arrival_order() {
    let mut taps = taps(&[SEAT_A, SEAT_B]);
    taps.modifiers(SEAT_B, MOD4, 0, MOD2, 0);
    taps.key(SEAT_A, KP_4, KeyAction::Press);
    taps.key(SEAT_B, KP_4, KeyAction::Press);
    taps.key(SEAT_A, KP_4, KeyAction::Release);
    let mut out = Vec::new();
    taps.drain(&mut out);
    let b_mods = KeyMods::SUPER.union(KeyMods::NUM_LOCK);
    assert_eq!(
        out,
        [
            rec(KeypadKey::Left, KeyAction::Press, KP_4, KeyMods::EMPTY),
            rec(KeypadKey::Kp4, KeyAction::Press, KP_4, b_mods),
            rec(KeypadKey::Left, KeyAction::Release, KP_4, KeyMods::EMPTY),
        ]
    );
}

#[test]
fn key_taps_conform() {
    let mut taps = taps(&[SEAT_A]);
    taps.modifiers(SEAT_A, MOD4, 0, MOD2, 0);
    taps.key(SEAT_A, KP_4, KeyAction::Press);
    taps.key(SEAT_A, KP_ENTER, KeyAction::Press);
    taps.key(SEAT_A, MAIN_4, KeyAction::Press);
    // A held key whose modifiers change before its release, and a repeat of a held key.
    taps.key(SEAT_A, KP_5, KeyAction::Press);
    taps.key(SEAT_A, KP_5, KeyAction::Press);
    taps.modifiers(SEAT_A, SHIFT, 0, 0, 0);
    taps.key(SEAT_A, KP_5, KeyAction::Release);
    let mods = KeyMods::SUPER.union(KeyMods::NUM_LOCK);
    let mut main = rec(KeypadKey::Kp4, KeyAction::Press, MAIN_4, mods);
    main.key = RecordedKey::MainTwin(KeypadKey::Kp4);
    key_tap_conformance(
        taps,
        &[
            rec(KeypadKey::Kp4, KeyAction::Press, KP_4, mods),
            rec(KeypadKey::Enter, KeyAction::Press, KP_ENTER, mods),
            main,
            rec(KeypadKey::Kp5, KeyAction::Press, KP_5, mods),
            rec(KeypadKey::Kp5, KeyAction::Release, KP_5, KeyMods::SHIFT),
        ],
    );
}
