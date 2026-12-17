use super::*;

#[test]
fn a_bare_letter_binding_takes_the_letter() {
    let mut b = default_bindings();
    b.push((witty_config::parse_chord("t").unwrap(), Action::NewTab));
    let out = run_bound(&[press_with(Key::T, Modifiers::NONE), text("t")], &b, &[]);
    assert_eq!(out, vec![Routed::Action(Action::NewTab)]);
}

/// The units [`pair_keys`] makes of `events` (untagged): each unit's event index and its press's text.
fn units_of(events: &[Event]) -> Vec<(usize, Option<&str>)> {
    let mut units = vec![UnitAt::default(); 3];
    pair_keys(events, &[], &mut units);
    units
        .iter()
        .filter_map(|u| u.unit(events))
        .map(|u| {
            let at = events
                .iter()
                .position(|e| std::ptr::eq(e, u.event))
                .expect("a unit's event is one of the frame's");
            (at, u.text)
        })
        .collect()
}

/// Why, the frame's events, its units, and what the router sends for them.
type PairCase<'a> = (
    &'a str,
    Vec<Event>,
    Vec<(usize, Option<&'a str>)>,
    Vec<Routed>,
);

#[test]
fn a_press_is_paired_with_the_text_that_follows_it() {
    let none = Modifiers::NONE;
    let long = "é".repeat(MAX_KEY_TEXT);
    let commit = Event::Ime(egui::ImeEvent::Commit("x".into()));
    let repeat_a = repeat_of(Key::A, Key::A);
    let cases: [PairCase<'_>; 8] = [
        (
            "a press and its text",
            vec![press_with(Key::A, none), text("a"), release(Key::A, none)],
            vec![(0, Some("a")), (2, None)],
            vec![
                sent(KeyCode::Char('a'), 0, KeyKind::Press, "a"),
                sent(KeyCode::Char('a'), 0, KeyKind::Release, ""),
            ],
        ),
        (
            "a dead key's press gets no text; the next key's press gets the composed one",
            vec![
                press_with(Key::Quote, none),
                press_with(Key::E, none),
                text("é"),
            ],
            vec![(0, None), (1, Some("é"))],
            vec![typed(Key::E, none, KeyKind::Press, "é")],
        ),
        (
            "two presses then one text: the text is the second's",
            vec![
                press_with(Key::A, none),
                press_with(Key::B, none),
                text("b"),
            ],
            vec![(0, None), (1, Some("b"))],
            vec![sent(KeyCode::Char('b'), 0, KeyKind::Press, "b")],
        ),
        (
            "a repeat with its text",
            vec![repeat_a.clone(), text("a")],
            vec![(0, Some("a"))],
            vec![sent(KeyCode::Char('a'), 0, KeyKind::Repeat, "a")],
        ),
        (
            "a text too long for a key event still pairs; the router types it alone",
            vec![press_with(Key::E, none), text(&long)],
            vec![(0, Some(long.as_str()))],
            vec![Routed::Text(long.clone())],
        ),
        (
            "an input method event between a press and a text: the text is bare",
            vec![press_with(Key::A, none), commit.clone(), text("a")],
            vec![(0, None), (1, None), (2, None)],
            vec![Routed::Text("a".into())],
        ),
        (
            "a release between a press and a text: the text is bare",
            vec![press_with(Key::A, none), release(Key::A, none), text("a")],
            vec![(0, None), (1, None), (2, None)],
            vec![Routed::Text("a".into())],
        ),
        (
            "a key that types nothing takes no text (Keypad `*` comes as text only)",
            vec![press_with(Key::ArrowLeft, none), text("*")],
            vec![(0, None), (1, None)],
            vec![
                sent(named(KeyName::Left), 0, KeyKind::Press, ""),
                Routed::Text("*".into()),
            ],
        ),
    ];
    let mut other = Vec::new();
    pair_keys(&[text("x")], &[], &mut other);
    for (why, events, units, routed) in cases {
        let mut paired = Vec::new();
        pair_keys(&events, &[], &mut paired);
        assert!(covers(&paired, &events), "{why}");
        assert!(!covers(&other, &events), "a shorter frame's units: {why}");
        assert_eq!(units_of(&events), units, "{why}");
        assert_eq!(run(&events), routed, "{why}");
    }

    // A keypad press that types nothing (KP_Begin, egui's Num5) takes no text either.
    let begin = KeyTag {
        key: KeypadKey::Begin.into(),
        code: 84,
        mods: KeyMods::EMPTY,
    };
    let events = [press_with(Key::Num5, none), text("*")];
    let mut units = Vec::new();
    pair_keys(&events, &[Some(begin), None], &mut units);
    let units: Vec<_> = units.iter().filter_map(|u| u.unit(&events)).collect();
    assert_eq!(
        units.iter().map(|u| (u.text, u.tag)).collect::<Vec<_>>(),
        [(None, Some(begin)), (None, None)]
    );

    // The buffer is reused: a second frame allocates nothing.
    let mut units = Vec::with_capacity(4);
    let cap = units.capacity();
    pair_keys(&[press_with(Key::A, none), text("a")], &[], &mut units);
    pair_keys(
        &[text("b"), commit, press_with(Key::B, none)],
        &[],
        &mut units,
    );
    assert_eq!((units.len(), units.capacity()), (3, cap));
}

#[test]
fn a_plain_key_goes_with_its_text() {
    let got = run(&[press_with(Key::A, Modifiers::NONE), text("a")]);
    assert_eq!(got, vec![sent(KeyCode::Char('a'), 0, KeyKind::Press, "a")]);
}

#[test]
fn a_text_key_without_text_goes_only_with_alt() {
    // A text key that got no text types nothing (#220): no press, and so
    // no release.
    let got = run(&[
        press_with(Key::A, Modifiers::NONE),
        release(Key::A, Modifiers::NONE),
    ]);
    assert_eq!(got, []);
    // With Alt held the press goes, for the engine's chord.
    let got = run(&[press_with(Key::A, Modifiers::ALT)]);
    assert_eq!(got, vec![sent(KeyCode::Char('a'), 2, KeyKind::Press, "")]);
}

/// The key event the router sends for `key` typing `text` (its code and
/// base layout follow the text, as for a composed character).
fn typed(key: Key, mods: Modifiers, kind: KeyKind, text: &str) -> Routed {
    Routed::Key(key_event(key, Some(key), mods, kind, text).expect("a key event"))
}

#[test]
fn a_dead_key_press_types_nothing() {
    // egui-winit 0.38 reports a dead key by its physical key, with no
    // `Text`; the composed character arrives as the next key's text.
    let none = Modifiers::NONE;
    let e_acute = typed(Key::E, none, KeyKind::Press, "é");
    let got = run(&[
        press_with(Key::Quote, none),
        press_with(Key::E, none),
        text("é"),
    ]);
    assert_eq!(got, vec![e_acute.clone()]);

    // The dead key alone in its frame, the vowel in the next.
    let mut r = KeyRouter::default();
    assert_eq!(run_with(&mut r, &[press_with(Key::Quote, none)]), []);
    assert_eq!(
        run_with(&mut r, &[press_with(Key::E, none), text("é")]),
        vec![e_acute.clone()]
    );

    // A modifier press between the dead key and the vowel.
    let shift = Modifiers::SHIFT;
    let got = run(&[
        press_with(Key::Quote, none),
        press_with(Key::ShiftLeft, shift),
        press_with(Key::E, shift),
        text("É"),
    ]);
    let mut shift_press = KeyEvent::new(named(KeyName::LeftShift), KeyKind::Press);
    shift_press.mods = 1;
    assert_eq!(
        got,
        vec![
            Routed::Key(shift_press),
            typed(Key::E, shift, KeyKind::Press, "É")
        ]
    );

    // A three-key Compose sequence (Compose on the Menu key, then ', then
    // e): only the last key types, its text the composed one.
    let menu = key_event(Key::Menu, Some(Key::Menu), none, KeyKind::Press, "").map(Routed::Key);
    let got = run(&[
        press_with(Key::Menu, none),
        press_with(Key::Quote, none),
        press_with(Key::E, none),
        text("é"),
    ]);
    assert_eq!(
        got,
        menu.into_iter()
            .chain([e_acute.clone()])
            .collect::<Vec<_>>()
    );

    // Shift held (a dead diaeresis on Shift+').
    let got = run(&[
        press_with(Key::Quote, shift),
        press_with(Key::E, shift),
        text("Ë"),
    ]);
    assert_eq!(got, vec![typed(Key::E, shift, KeyKind::Press, "Ë")]);

    // The dead key's release is not sent: its press was not.
    let mut r = KeyRouter::default();
    assert_eq!(run_with(&mut r, &[press_with(Key::Quote, none)]), []);
    assert_eq!(run_with(&mut r, &[release(Key::Quote, none)]), []);

    // A repeat of the dead key types nothing either.
    let repeat = Event::Key {
        key: Key::Quote,
        physical_key: Some(Key::Quote),
        pressed: true,
        repeat: true,
        modifiers: none,
    };
    assert_eq!(run(&[repeat]), []);
}

#[test]
fn named_key_goes_at_once() {
    let mut r = KeyRouter::default();
    let b = default_bindings();
    let mut out = Vec::new();
    r.route(
        &KeyUnit::lone(&press_with(Key::ArrowUp, Modifiers::NONE)),
        &mut KeyTagger::default(),
        &b,
        &[],
        &mut out,
    );
    assert_eq!(out, vec![sent(named(KeyName::Up), 0, KeyKind::Press, "")]);
}

#[test]
fn ctrl_letter_goes_at_once() {
    let mut r = KeyRouter::default();
    let b = default_bindings();
    let mut out = Vec::new();
    r.route(
        &KeyUnit::lone(&press_with(Key::C, Modifiers::CTRL)),
        &mut KeyTagger::default(),
        &b,
        &[],
        &mut out,
    );
    assert_eq!(out, vec![sent(KeyCode::Char('c'), 4, KeyKind::Press, "")]);
}

#[test]
fn text_without_a_key_is_text() {
    assert_eq!(run(&[text("日本")]), vec![Routed::Text("日本".into())]);
}

#[test]
fn text_too_long_for_a_key_event_is_sent_as_text() {
    // Sent once, as text: no press without text before it (#220), and so
    // no release after it.
    let long = "é".repeat(MAX_KEY_TEXT);
    let got = run(&[
        press_with(Key::E, Modifiers::NONE),
        text(&long),
        release(Key::E, Modifiers::NONE),
    ]);
    assert_eq!(got, vec![Routed::Text(long)]);
}

/// `route_press` sends text over `MAX_KEY_TEXT` as `Text`; `send_press` is never given it (#369 h).
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "route_press")]
fn send_press_is_never_given_text_over_the_cap() {
    let press = Press {
        key: Key::E,
        physical: None,
        mods: Modifiers::NONE,
        kind: KeyKind::Press,
        keypad: None,
        platform: 0,
        code: None,
        repeats: None,
    };
    KeyRouter::default().send_press(press, &"é".repeat(MAX_KEY_TEXT), &mut Vec::new());
}
