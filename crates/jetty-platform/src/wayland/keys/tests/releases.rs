use super::*;

#[test]
fn a_release_takes_its_presss_key_after_the_modifiers_change() {
    let mut t = tracker(SHARED);
    t.modifiers(0, 0, MOD2, 0);
    assert_eq!(
        t.key(KP_4, KeyAction::Press),
        Some(rec(
            KeypadKey::Kp4,
            KeyAction::Press,
            KP_4,
            KeyMods::NUM_LOCK
        ))
    );
    t.modifiers(SHIFT, 0, MOD2, 0);
    assert_eq!(
        t.key(KP_4, KeyAction::Release),
        Some(rec(
            KeypadKey::Kp4,
            KeyAction::Release,
            KP_4,
            KeyMods::SHIFT.union(KeyMods::NUM_LOCK)
        )),
        "the press's key, the release's modifiers"
    );
}

#[test]
fn a_release_with_no_recorded_press_makes_no_record() {
    needs_xkb();
    // (a) The press came before the keyboard focused our surface.
    let mut t = KeyTracker::default();
    t.keymap(SHARED);
    t.modifiers(0, 0, MOD2, 0);
    assert_eq!(t.key(KP_4, KeyAction::Press), None);
    t.enter();
    assert_eq!(t.key(KP_4, KeyAction::Release), None, "press before enter");

    // (b) Focus left and came back between the press and the release.
    let mut t = tracker(SHARED);
    t.modifiers(0, 0, MOD2, 0);
    assert!(t.key(KP_4, KeyAction::Press).is_some());
    t.leave();
    t.enter();
    assert_eq!(t.key(KP_4, KeyAction::Release), None, "press before leave");

    // (c) The tap went off and came back between the press and the release.
    let mut t = tracker(SHARED);
    t.modifiers(0, 0, MOD2, 0);
    assert!(t.key(KP_4, KeyAction::Press).is_some());
    t.keymap(b"");
    t.keymap(SHARED);
    assert_eq!(
        t.key(KP_4, KeyAction::Release),
        None,
        "press before the tap went off"
    );
}

#[test]
fn a_usable_new_keymap_keeps_a_held_press() {
    let mut t = tracker(SHARED);
    t.modifiers(0, 0, MOD2, 0);
    assert!(t.key(KP_4, KeyAction::Press).is_some());
    t.keymap(OWN);
    let release = t.key(KP_4, KeyAction::Release).expect("a release record");
    assert_eq!(release.key, KeypadKey::Kp4.into());
    assert_eq!(release.action, KeyAction::Release);
}
