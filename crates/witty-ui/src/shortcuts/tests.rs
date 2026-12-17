use super::*;
use witty_config::default_bindings;

/// No physical key: the logical key alone decides.
const LOGICAL: Option<Key> = None;

const CTRL_SHIFT: Modifiers = Modifiers {
    ctrl: true,
    shift: true,
    command: true,
    ..Modifiers::NONE
};

#[test]
fn shortcuts_match_defaults() {
    let b = default_bindings();
    assert_eq!(
        match_action(&b, Key::T, LOGICAL, CTRL_SHIFT),
        Some(Action::NewTab)
    );
    // Plain Ctrl+T belongs to the shell.
    assert_eq!(match_action(&b, Key::T, LOGICAL, Modifiers::CTRL), None);
    assert_eq!(
        match_action(&b, Key::Tab, LOGICAL, Modifiers::CTRL),
        Some(Action::NextTab)
    );
    assert_eq!(
        match_action(&b, Key::Tab, LOGICAL, CTRL_SHIFT),
        Some(Action::PrevTab)
    );
    assert_eq!(
        match_action(&b, Key::PageUp, LOGICAL, Modifiers::SHIFT),
        Some(Action::ScrollPageUp)
    );
    assert_eq!(
        match_action(&b, Key::ArrowLeft, LOGICAL, Modifiers::ALT),
        Some(Action::FocusLeft)
    );
    assert_eq!(
        match_action(&b, Key::Num0, LOGICAL, Modifiers::CTRL),
        Some(Action::FontReset)
    );
    // Alt+Shift+arrow splits that way; the arrow means the same direction
    // as Alt+arrow focus.
    let alt_shift = Modifiers::ALT | Modifiers::SHIFT;
    assert_eq!(
        match_action(&b, Key::ArrowRight, LOGICAL, alt_shift),
        Some(Action::SplitRight)
    );
    assert_eq!(
        match_action(&b, Key::ArrowDown, LOGICAL, alt_shift),
        Some(Action::SplitDown)
    );
    // Left and up have no split (new panes open right or below).
    assert_eq!(match_action(&b, Key::ArrowLeft, LOGICAL, alt_shift), None);
    assert_eq!(match_action(&b, Key::ArrowUp, LOGICAL, alt_shift), None);
}

#[test]
fn modifiers_must_match_exactly() {
    let b = default_bindings();
    let ctrl_alt_shift = Modifiers {
        alt: true,
        ..CTRL_SHIFT
    };
    assert_eq!(match_action(&b, Key::T, LOGICAL, ctrl_alt_shift), None);
    assert_eq!(match_action(&b, Key::T, LOGICAL, Modifiers::NONE), None);
    assert_eq!(
        match_action(&b, Key::ArrowLeft, LOGICAL, Modifiers::NONE),
        None
    );
    assert_eq!(
        match_action(&b, Key::PageUp, LOGICAL, Modifiers::NONE),
        None
    );
}

#[test]
fn plus_matches_plus_or_equals_and_ignores_shift() {
    let b = default_bindings();
    // Ctrl+= and Ctrl+Shift+= (the plus key on a US layout) both grow the font.
    for key in [Key::Plus, Key::Equals] {
        assert_eq!(
            match_action(&b, key, LOGICAL, Modifiers::CTRL),
            Some(Action::FontBigger)
        );
        assert_eq!(
            match_action(&b, key, LOGICAL, CTRL_SHIFT),
            Some(Action::FontBigger)
        );
    }
    // A user chord alt+shift+plus matches Shift+= on a US layout, or a plus
    // key that needs no shift (keypad, other layouts).
    let b = vec![(
        witty_config::parse_chord("alt+shift+plus").expect("valid chord"),
        Action::SplitRight,
    )];
    let alt_shift = Modifiers::ALT | Modifiers::SHIFT;
    assert_eq!(
        match_action(&b, Key::Equals, LOGICAL, alt_shift),
        Some(Action::SplitRight)
    );
    assert_eq!(
        match_action(&b, Key::Plus, LOGICAL, alt_shift),
        Some(Action::SplitRight)
    );
    assert_eq!(
        match_action(&b, Key::Plus, LOGICAL, Modifiers::ALT),
        Some(Action::SplitRight)
    );
}

#[test]
fn equals_stands_for_plus_without_shift_only_if_the_chord_has_none() {
    let mut b = default_bindings();
    b.push((
        witty_config::parse_chord("alt+shift+plus").expect("valid chord"),
        Action::SplitRight,
    ));
    // Alt+= is not Alt+Shift+plus: it goes to the shell.
    assert_eq!(match_action(&b, Key::Equals, LOGICAL, Modifiers::ALT), None);
    // Ctrl+plus needs no shift, so Ctrl+= still grows the font.
    assert_eq!(
        match_action(&b, Key::Equals, LOGICAL, Modifiers::CTRL),
        Some(Action::FontBigger)
    );
}

#[test]
fn ctrl_comma_opens_the_settings() {
    let b = default_bindings();
    assert_eq!(
        match_action(&b, Key::Comma, LOGICAL, Modifiers::CTRL),
        Some(Action::OpenSettings)
    );
    assert_eq!(match_action(&b, Key::Comma, LOGICAL, CTRL_SHIFT), None);
}

#[test]
fn minus_requires_the_exact_shift_state() {
    let b = default_bindings();
    assert_eq!(
        match_action(&b, Key::Minus, LOGICAL, Modifiers::CTRL),
        Some(Action::FontSmaller)
    );
    assert_eq!(match_action(&b, Key::Minus, LOGICAL, CTRL_SHIFT), None);
    assert_eq!(match_action(&b, Key::Minus, LOGICAL, Modifiers::ALT), None);
}

#[test]
fn user_bindings_with_function_and_named_keys_match() {
    let chord = |s: &str| witty_config::parse_chord(s).expect("valid chord");
    let b = vec![
        (chord("f5"), Action::Copy),
        (chord("f12"), Action::Paste),
        (chord("ctrl+space"), Action::SelectAll),
        (chord("alt+enter"), Action::NewTab),
        (chord("ctrl+insert"), Action::Copy),
        (chord("shift+insert"), Action::Paste),
        (chord("alt+9"), Action::NextTab),
        (chord("ctrl+home"), Action::ScrollPageUp),
    ];
    assert_eq!(
        match_action(&b, Key::F5, LOGICAL, Modifiers::NONE),
        Some(Action::Copy)
    );
    assert_eq!(
        match_action(&b, Key::F12, LOGICAL, Modifiers::NONE),
        Some(Action::Paste)
    );
    assert_eq!(
        match_action(&b, Key::Space, LOGICAL, Modifiers::CTRL),
        Some(Action::SelectAll)
    );
    assert_eq!(
        match_action(&b, Key::Enter, LOGICAL, Modifiers::ALT),
        Some(Action::NewTab)
    );
    assert_eq!(
        match_action(&b, Key::Insert, LOGICAL, Modifiers::CTRL),
        Some(Action::Copy)
    );
    assert_eq!(
        match_action(&b, Key::Insert, LOGICAL, Modifiers::SHIFT),
        Some(Action::Paste)
    );
    assert_eq!(
        match_action(&b, Key::Num9, LOGICAL, Modifiers::ALT),
        Some(Action::NextTab)
    );
    assert_eq!(
        match_action(&b, Key::Home, LOGICAL, Modifiers::CTRL),
        Some(Action::ScrollPageUp)
    );
    assert_eq!(match_action(&b, Key::F6, LOGICAL, Modifiers::NONE), None);
}

/// Digit chords name the key's position, as US prints it: Ctrl+Shift+1
/// is `!` on US, `1` on AZERTY's shifted digit row, and Ctrl+Alt+6 is
/// `-` on AZERTY.
#[test]
fn digit_chords_match_the_physical_key_first() {
    let b = default_bindings();
    let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
    let chord = |s: &str| witty_config::parse_chord(s).expect("valid chord");
    // AZERTY: the 6 key types `-`; Ctrl+Alt on it is still tab 6.
    assert_eq!(
        match_action(&b, Key::Minus, Some(Key::Num6), ctrl_alt),
        Some(Action::GoToTab6)
    );
    // AZERTY: the 3 key types `"`, the 4 key `'`.
    assert_eq!(
        match_action(&b, Key::Quote, Some(Key::Num3), ctrl_alt),
        Some(Action::GoToTab3)
    );
    // US: Ctrl+Shift+1 arrives as `!`.
    let user = vec![(chord("ctrl+shift+1"), Action::NewTab)];
    assert_eq!(
        match_action(&user, Key::Exclamationmark, Some(Key::Num1), CTRL_SHIFT),
        Some(Action::NewTab)
    );
    // QWERTZ: Shift+7 is `/`.
    let user = vec![(chord("ctrl+shift+7"), Action::NewTab)];
    assert_eq!(
        match_action(&user, Key::Slash, Some(Key::Num7), CTRL_SHIFT),
        Some(Action::NewTab)
    );
    // The shift state still has to match.
    assert_eq!(
        match_action(&user, Key::Num7, Some(Key::Num7), Modifiers::CTRL),
        None
    );
    // AZERTY Ctrl+6 (the `-` key): a ctrl+6 chord takes it first, else
    // the logical key still matches ctrl+minus.
    assert_eq!(
        match_action(&b, Key::Minus, Some(Key::Num6), Modifiers::CTRL),
        Some(Action::FontSmaller)
    );
    let mut both = default_bindings();
    both.push((chord("ctrl+6"), Action::NewTab));
    assert_eq!(
        match_action(&both, Key::Minus, Some(Key::Num6), Modifiers::CTRL),
        Some(Action::NewTab)
    );
    // A digit typed from another position (a layout that puts digits
    // elsewhere) still matches by its logical key.
    assert_eq!(
        match_action(&b, Key::Num0, Some(Key::P), Modifiers::CTRL),
        Some(Action::FontReset)
    );
}

/// Letters follow the layout: Dvorak's `t` is on QWERTY's `k`.
#[test]
fn letter_chords_match_the_logical_key_only() {
    let b = default_bindings();
    assert_eq!(
        match_action(&b, Key::T, Some(Key::K), CTRL_SHIFT),
        Some(Action::NewTab)
    );
    assert_eq!(match_action(&b, Key::K, Some(Key::T), CTRL_SHIFT), None);
}

#[test]
fn empty_bindings_match_nothing() {
    assert_eq!(match_action(&[], Key::T, LOGICAL, CTRL_SHIFT), None);
}

#[test]
fn a_navigation_key_on_a_digit_place_matches_only_its_own_key() {
    let b = default_bindings();
    let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
    let chord = |s: &str| witty_config::parse_chord(s).expect("valid chord");
    // A keypad key with Num Lock off sits on a digit's place but types no digit.
    let cases = [
        (Key::Insert, Key::Num0),
        (Key::End, Key::Num1),
        (Key::ArrowDown, Key::Num2),
        (Key::PageDown, Key::Num3),
        (Key::ArrowLeft, Key::Num4),
        (Key::ArrowRight, Key::Num6),
        (Key::Home, Key::Num7),
        (Key::ArrowUp, Key::Num8),
        (Key::PageUp, Key::Num9),
    ];
    for (key, place) in cases {
        assert_eq!(
            match_action(&b, key, Some(place), ctrl_alt),
            None,
            "{key:?} on {place:?}"
        );
    }
    // Its own chord still fires.
    let user = vec![
        (chord("ctrl+shift+1"), Action::NewTab),
        (chord("ctrl+shift+end"), Action::Copy),
    ];
    assert_eq!(
        match_action(&user, Key::End, Some(Key::Num1), CTRL_SHIFT),
        Some(Action::Copy)
    );
    // Keys that are no digit at all.
    let one = vec![(chord("ctrl+alt+1"), Action::GoToTab1)];
    assert_eq!(
        match_action(&one, Key::Enter, Some(Key::Num1), ctrl_alt),
        None
    );
    assert_eq!(match_action(&one, Key::F1, Some(Key::Num1), ctrl_alt), None);
    // A keypad 1 that types 1 still matches.
    assert_eq!(
        match_action(&b, Key::Num1, Some(Key::Num1), ctrl_alt),
        Some(Action::GoToTab1)
    );
    // The palette's path.
    assert!(!chord_matches(
        &chord("ctrl+alt+1"),
        Key::End,
        Some(Key::Num1),
        ctrl_alt
    ));
}
