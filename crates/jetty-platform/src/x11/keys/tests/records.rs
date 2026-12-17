//! The press, repeat and release rules, the modifiers, and the contract suite.

use super::*;
use crate::conformance::key_tap_conformance;

#[test]
fn a_keypad_press_and_its_release_make_records() {
    let mut tap = on();
    let got = feed(
        &mut tap,
        &[
            press(KEYPAD_4, MOD2),
            release(KEYPAD_4, MOD2),
            press(KEYPAD_4, 0),
        ],
    );
    assert_eq!(
        got,
        [
            rec(
                kp(KeypadKey::Kp4),
                KeyAction::Press,
                KEYPAD_4,
                KeyMods::NUM_LOCK
            ),
            rec(
                kp(KeypadKey::Kp4),
                KeyAction::Release,
                KEYPAD_4,
                KeyMods::NUM_LOCK
            ),
            rec(
                kp(KeypadKey::Left),
                KeyAction::Press,
                KEYPAD_4,
                KeyMods::EMPTY
            ),
        ]
    );
}

#[test]
fn an_autorepeat_makes_no_record() {
    let mut tap = on();
    let got = feed(
        &mut tap,
        &[
            press(KEYPAD_4, MOD2),
            press(KEYPAD_4, MOD2),
            press(KEYPAD_4, MOD2),
            release(KEYPAD_4, MOD2),
        ],
    );
    let actions: Vec<_> = got.iter().map(|r| r.action).collect();
    assert_eq!(actions, [KeyAction::Press, KeyAction::Release]);
}

#[test]
fn a_main_twin_is_recorded_by_its_place_and_other_keys_are_not() {
    let mut tap = on();
    let got = feed(
        &mut tap,
        &[
            press(KEY_A, 0),
            release(KEY_A, 0),
            press(MAIN_5, SHIFT),
            release(MAIN_5, SHIFT),
        ],
    );
    let five = RecordedKey::MainTwin(KeypadKey::Kp5);
    assert_eq!(
        got,
        [
            rec(five, KeyAction::Press, MAIN_5, KeyMods::SHIFT),
            rec(five, KeyAction::Release, MAIN_5, KeyMods::SHIFT),
        ]
    );
}

#[test]
fn a_release_with_no_recorded_press_makes_none() {
    let mut tap = on();
    assert_eq!(
        feed(&mut tap, &[release(KEYPAD_4, 0), release(MAIN_5, 0)]),
        []
    );
}

#[test]
fn records_carry_the_modifiers_of_their_own_event() {
    let mut tap = on();
    // The modifiers now say otherwise: the record goes by its event.
    let got = feed(
        &mut tap,
        &[state_notify(SHIFT), press(KEYPAD_4, MOD4 | MOD1)],
    );
    assert_eq!(got[0].mods, KeyMods::SUPER.union(KeyMods::ALT));
}

#[test]
fn a_focus_out_forgets_held_keys() {
    let mut tap = on();
    let focus_out = Event::FocusOut(FocusInEvent::default());
    let got = feed(
        &mut tap,
        &[
            press(KEYPAD_4, MOD2),
            focus_out,
            release(KEYPAD_4, MOD2),
            press(KEYPAD_4, MOD2),
        ],
    );
    let actions: Vec<_> = got.iter().map(|r| r.action).collect();
    assert_eq!(
        actions,
        [KeyAction::Press, KeyAction::Press],
        "no release after the focus left; the next press is a new one"
    );
}

#[test]
fn a_release_keeps_its_presss_name_after_num_lock() {
    let mut tap = on();
    let got = feed(
        &mut tap,
        &[press(KEYPAD_4, MOD2), state_notify(0), release(KEYPAD_4, 0)],
    );
    assert_eq!(
        got,
        [
            rec(
                kp(KeypadKey::Kp4),
                KeyAction::Press,
                KEYPAD_4,
                KeyMods::NUM_LOCK
            ),
            rec(
                kp(KeypadKey::Kp4),
                KeyAction::Release,
                KEYPAD_4,
                KeyMods::EMPTY
            ),
        ]
    );
}

#[test]
fn state_notify_gives_mods_now_while_the_map_is_there() {
    let mut tap = offline();
    assert_eq!(tap.mods_now(), None, "no connection");
    tap.take_event(&state_notify(MOD4));
    assert_eq!(tap.mods_now(), None, "no map");
    let mut tap = on();
    assert_eq!(tap.mods_now(), Some(KeyMods::EMPTY));
    tap.take_event(&state_notify(MOD4 | MOD2 | SHIFT));
    assert_eq!(
        tap.mods_now(),
        Some(
            KeyMods::SUPER
                .union(KeyMods::NUM_LOCK)
                .union(KeyMods::SHIFT)
        )
    );
}

#[test]
fn an_off_tap_records_nothing() {
    let mut tap = offline();
    assert_eq!(
        feed(&mut tap, &[press(KEYPAD_4, MOD2), release(KEYPAD_4, MOD2)]),
        []
    );
}

#[test]
fn x11_key_taps_conform() {
    let mut tap = on();
    for event in [
        press(KEYPAD_4, MOD2),
        press(KEYPAD_4, MOD2),
        state_notify(0),
        press(MAIN_5, 0),
        release(KEYPAD_4, 0),
        release(MAIN_5, 0),
        press(KEY_A, 0),
    ] {
        tap.take_event(&event);
    }
    let five = RecordedKey::MainTwin(KeypadKey::Kp5);
    key_tap_conformance(
        tap,
        &[
            rec(
                kp(KeypadKey::Kp4),
                KeyAction::Press,
                KEYPAD_4,
                KeyMods::NUM_LOCK,
            ),
            rec(five, KeyAction::Press, MAIN_5, KeyMods::EMPTY),
            rec(
                kp(KeypadKey::Kp4),
                KeyAction::Release,
                KEYPAD_4,
                KeyMods::EMPTY,
            ),
            rec(five, KeyAction::Release, MAIN_5, KeyMods::EMPTY),
        ],
    );
}
