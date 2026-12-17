use super::*;

#[test]
fn a_tagged_press_goes_as_its_keypad_key_with_its_text() {
    let none = Modifiers::NONE;
    let got = run_tagged(&[
        (press_with(Key::Num5, none), Some(kp(KeypadKey::Kp5))),
        (text("5"), None),
    ]);
    // The tag's Num Lock joins egui's bits.
    assert_eq!(got, vec![keypad(KeyName::Kp5, 128, KeyKind::Press, "5")]);
}

#[test]
fn a_tagged_press_that_gets_no_text_types_nothing() {
    // As for its main-row twin (#220): no press, and so no release.
    let none = Modifiers::NONE;
    let got = run_tagged(&[
        (press_with(Key::Num5, none), Some(kp(KeypadKey::Kp5))),
        (release(Key::Num5, none), None),
    ]);
    assert_eq!(got, []);
}

#[test]
fn a_tagged_key_that_types_nothing_goes_at_once() {
    let b = default_bindings();
    let mut r = KeyRouter::default();
    let mut out = Vec::new();
    let enter = press_with(Key::Enter, Modifiers::NONE);
    r.route(
        &KeyUnit {
            tag: Some(kp(KeypadKey::Enter)),
            ..KeyUnit::lone(&enter)
        },
        &mut KeyTagger::default(),
        &b,
        &[],
        &mut out,
    );
    let ctrl_5 = press_with(Key::Num5, Modifiers::CTRL);
    r.route(
        &KeyUnit {
            tag: Some(kp(KeypadKey::Kp5)),
            ..KeyUnit::lone(&ctrl_5)
        },
        &mut KeyTagger::default(),
        &b,
        &[],
        &mut out,
    );
    assert_eq!(
        out,
        vec![
            keypad(KeyName::KpEnter, 128, KeyKind::Press, ""),
            keypad(KeyName::Kp5, 4 | 128, KeyKind::Press, ""),
        ]
    );
}

#[test]
fn a_keypad_repeat_and_release_name_the_keypad_key() {
    let none = Modifiers::NONE;
    let got = run_tagged(&[
        (press_with(Key::Num5, none), Some(kp(KeypadKey::Kp5))),
        (text("5"), None),
        (repeat_of(Key::Num5, Key::Num5), None),
        (text("5"), None),
        (release(Key::Num5, none), None),
    ]);
    assert_eq!(
        got,
        vec![
            // The repeat and release carry the frame's modifiers: none known here.
            keypad(KeyName::Kp5, 128, KeyKind::Press, "5"),
            keypad(KeyName::Kp5, 0, KeyKind::Repeat, "5"),
            keypad(KeyName::Kp5, 0, KeyKind::Release, ""),
        ]
    );
    // Num Lock off: Keypad 4 is egui's ArrowLeft on the physical key Num4.
    let left = Event::Key {
        key: Key::ArrowLeft,
        physical_key: Some(Key::Num4),
        pressed: true,
        repeat: false,
        modifiers: none,
    };
    let left_up = Event::Key {
        key: Key::ArrowLeft,
        physical_key: Some(Key::Num4),
        pressed: false,
        repeat: false,
        modifiers: none,
    };
    let got = run_tagged(&[
        (
            left,
            Some(KeyTag {
                key: KeypadKey::Left.into(),
                code: 84,
                mods: KeyMods::EMPTY,
            }),
        ),
        (repeat_of(Key::ArrowLeft, Key::Num4), None),
        (left_up, None),
    ]);
    assert_eq!(
        got,
        vec![
            keypad(KeyName::KpLeft, 0, KeyKind::Press, ""),
            keypad(KeyName::KpLeft, 0, KeyKind::Repeat, ""),
            keypad(KeyName::KpLeft, 0, KeyKind::Release, ""),
        ]
    );
}

#[test]
fn keypad_begin_types_nothing_so_it_goes_at_once() {
    // Keypad 5 with Num Lock off (or Shift+Keypad 5 with it on) is KP_Begin: egui's Num5, with no `Text`.
    let none = Modifiers::NONE;
    let begin = KeyTag {
        key: KeypadKey::Begin.into(),
        code: 84,
        mods: KeyMods::EMPTY,
    };
    let got = run_tagged(&[
        (press_with(Key::Num5, none), Some(begin)),
        (repeat_of(Key::Num5, Key::Num5), None),
        (release(Key::Num5, none), None),
    ]);
    assert_eq!(
        got,
        vec![
            keypad(KeyName::KpBegin, 0, KeyKind::Press, ""),
            keypad(KeyName::KpBegin, 0, KeyKind::Repeat, ""),
            keypad(KeyName::KpBegin, 0, KeyKind::Release, ""),
        ]
    );
}

#[test]
fn a_keypad_begin_press_fires_no_digit_shortcut() {
    // Keypad 5 with Num Lock off is Begin, egui's `Num5`: it is no 5, so Ctrl+Alt on it is no GoToTab5.
    let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
    let begin = KeyTag {
        key: KeypadKey::Begin.into(),
        code: 84,
        mods: KeyMods::EMPTY,
    };
    let got = run_tagged(&[(press_with(Key::Num5, ctrl_alt), Some(begin))]);
    assert_eq!(got, vec![keypad(KeyName::KpBegin, 6, KeyKind::Press, "")]);
    // The same press untagged, or tagged Kp5, is the shortcut.
    let got = run_tagged(&[(press_with(Key::Num5, ctrl_alt), None)]);
    assert_eq!(got, vec![Routed::Action(Action::GoToTab5)]);
    let got = run_tagged(&[(press_with(Key::Num5, ctrl_alt), Some(kp(KeypadKey::Kp5)))]);
    assert_eq!(got, vec![Routed::Action(Action::GoToTab5)]);
}

#[test]
fn a_main_row_repeat_after_a_keypad_press_stays_the_main_row_key() {
    // egui gives both 5 keys the physical key Num5: the name sticks to the press, not the key.
    let none = Modifiers::NONE;
    let got = run_tagged(&[
        (press_with(Key::Num5, none), Some(kp(KeypadKey::Kp5))),
        (text("5"), None),
        (release(Key::Num5, none), None),
        (press_with(Key::Num5, none), None),
        (text("5"), None),
        (repeat_of(Key::Num5, Key::Num5), None),
        (text("5"), None),
    ]);
    assert_eq!(
        got[2..],
        [
            sent(KeyCode::Char('5'), 0, KeyKind::Press, "5"),
            sent(KeyCode::Char('5'), 0, KeyKind::Repeat, "5"),
        ]
    );
}

/// A tagger begun on a tap holding `records`, with the tap's modifiers `mods`.
fn tagger_with(
    records: &[witty_platform::KeyRecord],
    mods: Option<KeyMods>,
) -> (FakeTap, KeyTagger) {
    let tap = FakeTap::default();
    tap.set_mods(mods);
    for r in records {
        tap.push(*r);
    }
    let mut tagger = KeyTagger::default();
    tagger.begin_frame(&mut tap.clone());
    (tap, tagger)
}

fn multiply_record(action: witty_platform::KeyAction) -> witty_platform::KeyRecord {
    witty_platform::KeyRecord {
        key: KeypadKey::Multiply.into(),
        action,
        code: 63,
        mods: KeyMods::NUM_LOCK,
    }
}

#[test]
fn a_bare_star_with_a_keypad_multiply_record_goes_as_the_keypad_key() {
    use witty_platform::KeyAction;
    let (tap, mut tagger) = tagger_with(&[multiply_record(KeyAction::Press)], None);
    let mut r = KeyRouter::default();
    let b = default_bindings();
    let got = run_frame(&mut r, &mut tagger, &[(text("*"), None)], &b);
    assert_eq!(
        got,
        vec![keypad(KeyName::KpMultiply, 128, KeyKind::Press, "*")]
    );
    tap.push(multiply_record(KeyAction::Release));
    tagger.begin_frame(&mut tap.clone());
    let got = run_frame(&mut r, &mut tagger, &[], &b);
    assert_eq!(
        got,
        vec![keypad(KeyName::KpMultiply, 0, KeyKind::Release, "")],
        "the release carries the frame's modifiers (none known here)"
    );
}

#[test]
fn a_keypad_multiply_release_is_sent_only_after_its_press() {
    // The router sent no press (the text went with a shortcut's press), so it sends no release.
    use witty_platform::KeyAction;
    let (tap, mut tagger) = tagger_with(&[multiply_record(KeyAction::Press)], None);
    let mut r = KeyRouter::default();
    let mut b = default_bindings();
    b.push((
        witty_config::parse_chord("shift+8").unwrap(),
        Action::NewTab,
    ));
    let got = run_frame(
        &mut r,
        &mut tagger,
        &[
            (press_with(Key::Num8, Modifiers::SHIFT), None),
            (text("*"), None),
        ],
        &b,
    );
    assert_eq!(got, vec![Routed::Action(Action::NewTab)]);
    tap.push(multiply_record(KeyAction::Release));
    tagger.begin_frame(&mut tap.clone());
    assert_eq!(run_frame(&mut r, &mut tagger, &[], &b), vec![]);
}

#[test]
fn a_tagged_press_a_shortcut_takes_fires_the_shortcut() {
    // Shortcuts match egui's key: Keypad Enter fires a binding on `enter`, and its release goes nowhere.
    let mut b = default_bindings();
    b.push((witty_config::parse_chord("enter").unwrap(), Action::NewTab));
    let none = Modifiers::NONE;
    let got = run_tagged_with(
        &mut KeyRouter::default(),
        &[
            (press_with(Key::Enter, none), Some(kp(KeypadKey::Enter))),
            (release(Key::Enter, none), None),
        ],
        &b,
    );
    assert_eq!(got, vec![Routed::Action(Action::NewTab)]);
}
