use super::*;

#[test]
fn typing_searches_backward_from_the_bottom() {
    let mut b = bar();
    let (_, q) = searched(send(&mut b, &text("a")));
    assert_eq!(q.pattern, "a");
    assert_eq!(q.from, at(edges().start));
    assert_eq!(q.direction, Direction::Backward);
    assert_eq!(q.kind, PatternKind::Literal);
    assert_eq!(q.case, CaseMode::Smart);
    assert_eq!(b.status, SearchStatus::Searching);
    let (_, q) = searched(send(&mut b, &text("b")));
    assert_eq!((q.pattern.as_str(), q.from), ("ab", at(edges().start)));
    let (_, q) = searched(send(&mut b, &press_with(Key::Backspace, Modifiers::NONE)));
    assert_eq!(q.pattern, "a");
    assert_eq!(
        send(&mut b, &press_with(Key::Backspace, Modifiers::NONE)),
        BarKey::Consumed
    );
    assert_eq!((b.query(), b.status), ("", SearchStatus::Idle));
    // Nothing left to delete.
    assert_eq!(
        send(&mut b, &press_with(Key::Backspace, Modifiers::NONE)),
        BarKey::Consumed
    );
}

#[test]
fn enter_and_shift_enter_move_from_the_current_match() {
    let mut b = bar();
    let id = type_query(&mut b, "x");
    b.on_result(id, SearchOutcome::Found(r(18, 4, 4)));
    assert_eq!(b.current, Some(r(18, 4, 4)));
    assert_eq!(b.status, SearchStatus::Found { wrapped: false });

    let (id, q) = searched(send(&mut b, &press_with(Key::Enter, Modifiers::NONE)));
    assert_eq!((q.direction, q.from), (Direction::Backward, at(p(18, 4))));
    b.on_result(id, SearchOutcome::Found(r(9, 0, 0)));
    assert_eq!(b.current, Some(r(9, 0, 0)));

    let (_, q) = searched(send(&mut b, &press_with(Key::Enter, Modifiers::SHIFT)));
    assert_eq!((q.direction, q.from), (Direction::Forward, at(p(9, 0))));
    assert_eq!(q.pattern, "x");
}

#[test]
fn search_bar_swallows_typing_and_paste() {
    let mut b = bar();
    let keys = [
        press_with(Key::A, Modifiers::NONE),
        press_with(Key::Tab, Modifiers::NONE),
        press_with(Key::ArrowUp, Modifiers::NONE),
        press_with(Key::PageUp, Modifiers::SHIFT),
        press_with(Key::F12, Modifiers::NONE),
        press_with(Key::C, Modifiers::CTRL),
        press_with(Key::D, Modifiers::CTRL),
        press_with(Key::T, Modifiers::CTRL | Modifiers::SHIFT),
        press_with(Key::Space, Modifiers::CTRL | Modifiers::SHIFT),
        Event::Key {
            key: Key::A,
            physical_key: Some(Key::A),
            pressed: false,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
    ];
    for ev in &keys {
        assert_eq!(send(&mut b, ev), BarKey::Consumed, "{ev:?}");
    }
    assert_eq!(b.query(), "");

    // Typed text and pasted text go into the query.
    let (_, q) = searched(send(&mut b, &text("ls")));
    assert_eq!(q.pattern, "ls");
    let (_, q) = searched(send(&mut b, &Event::Paste(" -la\n".into())));
    assert_eq!(q.pattern, "ls -la", "control characters are dropped");

    // The paste chord asks for the clipboard; its own text is dropped.
    assert_eq!(
        send_typed(
            &mut b,
            &press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT),
            "V"
        ),
        BarKey::Paste
    );
    assert_eq!(b.query(), "ls -la");

    // A Ctrl chord's text never lands in the query either.
    assert_eq!(
        send_typed(&mut b, &press_with(Key::C, Modifiers::CTRL), "c"),
        BarKey::Consumed
    );
    assert_eq!(b.query(), "ls -la");

    // A plain key's text is typed.
    let (_, q) = searched(send_typed(
        &mut b,
        &press_with(Key::X, Modifiers::NONE),
        "x",
    ));
    assert_eq!(q.pattern, "ls -lax");

    // A new bar types the first text it gets: the text of the chord that
    // opened it went with that chord's unit, before the bar opened.
    let mut fresh = SearchBar::new(t());
    let (_, q) = searched(send(&mut fresh, &text("*")));
    assert_eq!(q.pattern, "*");

    assert_eq!(
        send(&mut b, &press_with(Key::Escape, Modifiers::NONE)),
        BarKey::Close
    );
}

#[test]
fn find_chord_closes_the_bar_and_copy_chord_copies() {
    let mut b = bar();
    type_query(&mut b, "x");
    let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
    assert_eq!(
        send_typed(&mut b, &press_with(Key::C, ctrl_shift), "C"),
        BarKey::Copy
    );
    assert_eq!(b.query(), "x", "the copy chord types nothing");
    assert_eq!(send(&mut b, &press_with(Key::F, ctrl_shift)), BarKey::Close);
}

#[test]
fn query_is_capped() {
    let mut b = bar();
    let full = "a".repeat(MAX_SEARCH_PATTERN + 10);
    let (_, q) = searched(send(&mut b, &Event::Paste(full)));
    assert_eq!(q.pattern.len(), MAX_SEARCH_PATTERN);
    assert_eq!(send(&mut b, &text("b")), BarKey::Consumed);
    assert_eq!(b.query().len(), MAX_SEARCH_PATTERN);

    // A character that does not fit whole is not split.
    let mut b = bar();
    send(&mut b, &Event::Paste("a".repeat(MAX_SEARCH_PATTERN - 1)));
    assert_eq!(send(&mut b, &text("é")), BarKey::Consumed);
    assert_eq!(b.query().len(), MAX_SEARCH_PATTERN - 1);
}

#[test]
fn alt_r_toggles_regex() {
    let mut b = bar();
    // With no query it only flips the flag.
    assert_eq!(
        send(&mut b, &press_with(Key::R, Modifiers::ALT)),
        BarKey::Consumed
    );
    assert!(b.regex);
    send(&mut b, &press_with(Key::R, Modifiers::ALT));
    assert!(!b.regex);

    let (_, q) = searched(send(&mut b, &text("a.b")));
    assert_eq!(q.kind, PatternKind::Literal);
    // The platform's text for Alt+R is not typed.
    let (_, q) = searched(send_typed(&mut b, &press_with(Key::R, Modifiers::ALT), "r"));
    assert_eq!((q.kind, q.from), (PatternKind::Regex, at(edges().start)));
    assert!(b.regex);
    assert_eq!(b.query(), "a.b");
    let (_, q) = searched(send(&mut b, &press_with(Key::R, Modifiers::ALT)));
    assert_eq!(q.kind, PatternKind::Literal);
}
