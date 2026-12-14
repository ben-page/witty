use super::*;

#[test]
fn release_of_a_sent_press_is_sent() {
    let got = run(&[
        press_with(Key::ArrowUp, Modifiers::NONE),
        release(Key::ArrowUp, Modifiers::NONE),
    ]);
    assert_eq!(
        got,
        vec![
            sent(named(KeyName::Up), 0, KeyKind::Press, ""),
            sent(named(KeyName::Up), 0, KeyKind::Release, ""),
        ]
    );
}

#[test]
fn a_release_carries_the_presss_key_and_the_current_mods() {
    let got = run(&[
        press_with(Key::A, Modifiers::NONE),
        text("a"),
        release(Key::A, Modifiers::CTRL),
    ]);
    assert_eq!(got[1], sent(KeyCode::Char('a'), 4, KeyKind::Release, ""));
}

#[test]
fn release_of_a_shortcut_press_is_not_sent() {
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    let got = run(&[press_with(Key::T, ctrl_shift), release(Key::T, ctrl_shift)]);
    assert_eq!(got, vec![Routed::Action(Action::NewTab)]);
}

#[test]
fn forget_drops_owed_releases() {
    let mut r = KeyRouter::default();
    let got = run_with(&mut r, &[press_with(Key::ArrowUp, Modifiers::NONE)]);
    assert_eq!(got.len(), 1);
    r.forget();
    assert_eq!(
        run_with(&mut r, &[release(Key::ArrowUp, Modifiers::NONE)]),
        []
    );
}

#[test]
fn modifier_keys_are_sent_as_key_events() {
    let got = run(&[
        press_with(Key::ShiftLeft, Modifiers::SHIFT),
        release(Key::ShiftLeft, Modifiers::NONE),
    ]);
    let named_shift = |kind, mods| {
        let mut e = KeyEvent::new(named(KeyName::LeftShift), kind);
        e.mods = mods;
        Routed::Key(e)
    };
    assert_eq!(
        got,
        vec![
            named_shift(KeyKind::Press, 1),
            named_shift(KeyKind::Release, 0)
        ]
    );
}

#[test]
fn a_press_without_text_before_a_shortcut_goes_only_with_alt() {
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    // The press got no text, so it types nothing (#220).
    let got = run(&[
        press_with(Key::A, Modifiers::NONE),
        press_with(Key::T, ctrl_shift),
    ]);
    assert_eq!(got, vec![Routed::Action(Action::NewTab)]);
    // An Alt press without text goes before the shortcut.
    let got = run(&[
        press_with(Key::A, Modifiers::ALT),
        press_with(Key::T, ctrl_shift),
    ]);
    assert_eq!(
        got,
        vec![
            sent(KeyCode::Char('a'), 2, KeyKind::Press, ""),
            Routed::Action(Action::NewTab)
        ]
    );
}

#[test]
fn alt_punctuation_carries_its_text() {
    let alt_shift = Modifiers::ALT | Modifiers::SHIFT;
    let got = run(&[press_with(Key::Period, alt_shift), text(">")]);
    let mut want = KeyEvent::new(KeyCode::Char('.'), KeyKind::Press);
    want.mods = 3;
    want.text = jetty_protocol::WireText::cut(">");
    want.shifted = Some('>');
    want.base_layout = Some('.');
    assert_eq!(got, vec![Routed::Key(want)]);
}

#[test]
fn repeat_is_a_repeat() {
    let repeat = Event::Key {
        key: Key::A,
        physical_key: Some(Key::A),
        pressed: true,
        repeat: true,
        modifiers: Modifiers::NONE,
    };
    let got = run(&[repeat, text("a")]);
    assert_eq!(got, vec![sent(KeyCode::Char('a'), 0, KeyKind::Repeat, "a")]);
}

#[test]
fn a_shortcut_takes_its_text() {
    // Some platforms send a text event alongside a modified key (egui-winit
    // notes this for Ctrl chords); it goes with the shortcut's press.
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    let got = run(&[press_with(Key::T, ctrl_shift), text("T")]);
    assert_eq!(got, vec![Routed::Action(Action::NewTab)]);
}

#[test]
fn the_next_press_takes_its_own_text() {
    let got = run(&[
        press_with(Key::Enter, Modifiers::NONE),
        press_with(Key::B, Modifiers::NONE),
        text("b"),
    ]);
    assert_eq!(
        got,
        vec![
            sent(named(KeyName::Enter), 0, KeyKind::Press, ""),
            sent(KeyCode::Char('b'), 0, KeyKind::Press, "b"),
        ]
    );
}

#[test]
fn a_text_in_the_frame_after_a_shortcut_is_typed() {
    let mut r = KeyRouter::default();
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    run_with(&mut r, &[press_with(Key::T, ctrl_shift)]);
    assert_eq!(
        run_with(&mut r, &[text("é")]),
        vec![Routed::Text("é".into())]
    );
}

#[test]
fn profile_shortcut_routes_to_profile() {
    let b = default_bindings();
    let profiles = [(jetty_config::parse_chord("ctrl+shift+k").unwrap(), 1)];
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    let out = run_bound(
        &[
            press_with(Key::K, ctrl_shift),
            press_with(Key::T, ctrl_shift),
        ],
        &b,
        &profiles,
    );
    assert_eq!(
        out,
        vec![Routed::Profile(1), Routed::Action(Action::NewTab)]
    );
}

/// The default profile shortcuts work on US, where Ctrl+Shift+1
/// arrives as `!`, and its text is not typed.
#[test]
fn ctrl_shift_digit_opens_the_profile_in_that_place() {
    let b = default_bindings();
    let s = jetty_config::Settings::default();
    let profiles = jetty_config::profile_bindings(&s.profiles, &b).unwrap();
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    let bang = Event::Key {
        key: Key::Exclamationmark,
        physical_key: Some(Key::Num1),
        pressed: true,
        repeat: false,
        modifiers: ctrl_shift,
    };
    let out = run_bound(&[bang, text("!")], &b, &profiles);
    assert_eq!(out, vec![Routed::Profile(0)]);
}

/// Keypad 4 with Num Lock off, Shift held: egui's `ArrowLeft` on the 4's place. It moves the tab, not
/// profile four.
#[test]
fn ctrl_shift_keypad_left_moves_the_tab_not_profile_four() {
    let b = default_bindings();
    let profiles = [(
        jetty_config::parse_chord("ctrl+shift+4").expect("valid chord"),
        3,
    )];
    let left = Event::Key {
        key: Key::ArrowLeft,
        physical_key: Some(Key::Num4),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::CTRL | Modifiers::SHIFT,
    };
    let out = run_bound(&[left], &b, &profiles);
    assert_eq!(out, vec![Routed::Action(Action::MoveTabLeft)]);
}

#[test]
fn ctrl_minus_stays_a_shortcut() {
    // The font shortcut is matched before the key reaches the engine.
    let got = run(&[press_with(Key::Minus, Modifiers::CTRL)]);
    assert_eq!(got, vec![Routed::Action(Action::FontSmaller)]);
}

#[test]
fn ctrl_c_and_ctrl_v_go_to_the_shell() {
    let got = run(&[
        press_with(Key::C, Modifiers::CTRL),
        press_with(Key::V, Modifiers::CTRL),
    ]);
    assert_eq!(
        got,
        vec![
            sent(KeyCode::Char('c'), 4, KeyKind::Press, ""),
            sent(KeyCode::Char('v'), 4, KeyKind::Press, ""),
        ]
    );
}

#[test]
fn paste_binding_and_shift_insert_paste() {
    let got = run(&[
        press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT),
        press_with(Key::Insert, Modifiers::SHIFT),
    ]);
    assert_eq!(
        got,
        vec![Routed::Action(Action::Paste), Routed::Action(Action::Paste)]
    );
    assert_eq!(
        run(&[Event::Paste("hi".into())]),
        vec![Routed::Paste("hi".into())]
    );
}
