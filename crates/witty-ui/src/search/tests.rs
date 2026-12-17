use super::*;
use crate::test_events::{press_with, text};
use witty_protocol::{CaseMode, Pos, ScreenView, SearchFrom};

fn t() -> TerminalId {
    TerminalId::from(4)
}

fn p(line: u64, offset: u32) -> Pos {
    Pos::new(ScreenView::Primary, line, offset)
}

fn r(line: u64, from: u32, to: u32) -> PosRange {
    PosRange::new(p(line, from), p(line, to))
}

/// The viewport ends at line 20.
fn edges() -> SearchEdges {
    SearchEdges {
        start: p(20, u32::MAX),
    }
}

/// A search from `at`.
fn at(at: Pos) -> SearchFrom {
    SearchFrom::At(at)
}

/// The primary screen's edge, where a search on it wraps from.
const EDGE: SearchFrom = SearchFrom::Edge(ScreenView::Primary);

fn bar() -> SearchBar {
    SearchBar::new(t())
}

fn send(b: &mut SearchBar, ev: &Event) -> BarKey {
    send_at(b, &KeyUnit::lone(ev), edges())
}

/// The press `ev` with the text it typed, as one unit.
fn send_typed(b: &mut SearchBar, ev: &Event, text: &str) -> BarKey {
    let unit = KeyUnit {
        text: Some(text),
        ..KeyUnit::lone(ev)
    };
    send_at(b, &unit, edges())
}

fn send_at(b: &mut SearchBar, unit: &KeyUnit<'_>, edges: SearchEdges) -> BarKey {
    let bindings = witty_config::default_bindings();
    b.key(
        unit,
        &BarInput {
            bindings: &bindings,
            edges,
        },
    )
}

/// The search a result asks to send.
fn search_of(k: Option<ClientMsg>) -> (u32, SearchQuery) {
    match k {
        Some(ClientMsg::Search {
            term,
            request,
            query,
        }) => {
            assert_eq!(term, t());
            (request, query)
        }
        other => panic!("expected a search, got {other:?}"),
    }
}

fn searched(k: BarKey) -> (u32, SearchQuery) {
    match k {
        BarKey::Send(m) => search_of(Some(m)),
        other => panic!("expected a search, got {other:?}"),
    }
}

fn type_query(b: &mut SearchBar, q: &str) -> u32 {
    searched(send(b, &text(q))).0
}

#[test]
fn a_reopened_bar_ignores_the_old_bars_answers() {
    let rows = [p(19, 0), p(20, 0)];
    let mut slot = SearchSlot::default();
    let mut first = slot.open(t());
    let old = type_query(&mut first, "x");
    let Some(ClientMsg::SearchVisible { request: old_v, .. }) = first.visible_request(&rows, 5)
    else {
        panic!("expected a visible request");
    };
    // Esc, then Ctrl+Shift+F again on the same terminal.
    slot.close(&first);
    let mut bar = slot.open(t());
    let new = type_query(&mut bar, "y");
    assert!(new != old && new != old_v, "ids are not reused");
    assert_eq!(bar.on_result(old, SearchOutcome::NotFound), None);
    assert_eq!(bar.status, SearchStatus::Searching);
    assert_eq!(bar.on_result(old_v, SearchOutcome::Found(r(1, 0, 0))), None);
    let Some(ClientMsg::SearchVisible { request, .. }) = bar.visible_request(&rows, 5) else {
        panic!("expected a visible request");
    };
    assert!(request != old && request != old_v);
    bar.on_matches(old_v, &[r(19, 0, 0)]);
    assert_eq!(bar.visible.len(), 0, "the old bar's highlights");
    bar.on_matches(request, &[r(20, 0, 0)]);
    assert_eq!(bar.visible, [r(20, 0, 0)]);

    // A bar on another terminal (opening one closes the last) keeps
    // counting. (An open bar on the same terminal stays as it is: the
    // window's `open_search`.)
    slot.close(&bar);
    let mut other = slot.open(TerminalId::from(9));
    let BarKey::Send(ClientMsg::Search { request: z, .. }) = send(&mut other, &text("z")) else {
        panic!("expected a search");
    };
    assert!(z > request, "{z} after {request}");
}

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
fn not_found_wraps_once_from_the_edge() {
    let mut b = bar();
    let id = type_query(&mut b, "x");
    b.on_result(id, SearchOutcome::Found(r(18, 4, 4)));

    // Backward from the current match finds nothing older: once more
    // from the edge of the text, past the newest cell.
    let (id, _) = searched(send(&mut b, &press_with(Key::Enter, Modifiers::NONE)));
    let (id, q) = search_of(b.on_result(id, SearchOutcome::NotFound));
    assert_eq!((q.direction, q.from), (Direction::Backward, EDGE));
    assert_eq!(b.status, SearchStatus::Searching);
    let shown = b.on_result(id, SearchOutcome::Found(r(27, 1, 1)));
    assert!(matches!(shown, Some(ClientMsg::ScrollTo { .. })));
    assert_eq!(b.status, SearchStatus::Found { wrapped: true });
    assert_eq!(b.status.text(), "Wrapped");
    assert_eq!(b.current, Some(r(27, 1, 1)));

    // Forward wraps from the edge, before the oldest cell, and only once.
    let (id, _) = searched(send(&mut b, &press_with(Key::Enter, Modifiers::SHIFT)));
    let (id, q) = search_of(b.on_result(id, SearchOutcome::NotFound));
    assert_eq!((q.direction, q.from), (Direction::Forward, EDGE));
    assert_eq!(b.on_result(id, SearchOutcome::NotFound), None);
    assert_eq!((b.status, b.current), (SearchStatus::NotFound, None));
    assert_eq!(b.status.text(), "No matches");

    // At the live bottom with no current match the search still wraps once: past the viewport's last cell the
    // screen may hold newer text, and the edge reaches it.
    let mut b = bar();
    let (id, _) = searched(send(&mut b, &text("q")));
    let (id, q) = search_of(b.on_result(id, SearchOutcome::NotFound));
    assert_eq!(q.from, EDGE);
    assert_eq!(b.on_result(id, SearchOutcome::NotFound), None);
    assert_eq!(b.status, SearchStatus::NotFound);

    // Gone drops the current match, then behaves like NotFound.
    let mut b = bar();
    let id = type_query(&mut b, "x");
    b.on_result(id, SearchOutcome::Found(r(18, 4, 4)));
    let (id, _) = searched(send(&mut b, &press_with(Key::Enter, Modifiers::NONE)));
    let (_, q) = search_of(b.on_result(id, SearchOutcome::Gone));
    assert_eq!(q.from, EDGE);
    assert_eq!(b.current, None);
}

#[test]
fn typing_while_scrolled_back_wraps_to_newer_text() {
    let mut b = bar();
    let id = type_query(&mut b, "x");
    let (_, q) = search_of(b.on_result(id, SearchOutcome::NotFound));
    assert_eq!((q.direction, q.from), (Direction::Backward, EDGE));
}

#[test]
fn bad_pattern_says_invalid() {
    let mut b = bar();
    send(&mut b, &press_with(Key::R, Modifiers::ALT));
    let id = type_query(&mut b, "(");
    b.visible.push(r(19, 0, 0));
    assert_eq!(
        b.on_result(
            id,
            SearchOutcome::BadPattern(witty_protocol::WireText::cut("unclosed"))
        ),
        None
    );
    assert_eq!(b.status, SearchStatus::BadQuery);
    assert_eq!(b.status.text(), "Invalid pattern");
    assert_eq!(b.visible.len(), 0);
    assert_eq!(b.visible_request(&[p(19, 0), p(20, 0)], 5), None);
    // Enter does not resend a pattern known to be bad.
    assert_eq!(
        send(&mut b, &press_with(Key::Enter, Modifiers::NONE)),
        BarKey::Consumed
    );
}

#[test]
fn results_for_stale_ids_are_ignored() {
    let mut b = bar();
    let old = type_query(&mut b, "a");
    let new = type_query(&mut b, "b");
    assert_eq!(b.on_result(old, SearchOutcome::Found(r(5, 0, 0))), None);
    assert_eq!((b.current, b.status), (None, SearchStatus::Searching));
    assert!(b.on_result(new, SearchOutcome::Found(r(6, 0, 1))).is_some());
    assert_eq!(b.current, Some(r(6, 0, 1)));
    // A late duplicate of the answered one changes nothing.
    assert_eq!(b.on_result(new, SearchOutcome::Found(r(1, 0, 1))), None);
    assert_eq!(b.current, Some(r(6, 0, 1)));

    // Visible matches: an answer for an older query is dropped.
    let rows = [p(19, 0), p(20, 0)];
    let Some(ClientMsg::SearchVisible { request: v1, .. }) = b.visible_request(&rows, 5) else {
        panic!("expected a visible request");
    };
    type_query(&mut b, "c");
    b.on_matches(v1, &[r(19, 0, 2)]);
    assert!(b.visible.is_empty(), "answer for the query \"ab\"");
    b.on_matches(v1.wrapping_add(100), &[r(19, 0, 2)]);
    assert!(b.visible.is_empty(), "no such request");
    let Some(ClientMsg::SearchVisible { request: v2, .. }) = b.visible_request(&rows, 5) else {
        panic!("the query changed: a new request");
    };
    b.on_matches(v2, &[r(19, 0, 2), r(20, 1, 3)]);
    assert_eq!(b.visible, [r(19, 0, 2), r(20, 1, 3)]);
    b.on_matches(v2, &[r(20, 0, 0)]);
    assert_eq!(b.visible, [r(19, 0, 2), r(20, 1, 3)], "answered already");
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

#[test]
fn found_asks_to_scroll_to_it() {
    let mut b = bar();
    let id = type_query(&mut b, "x");
    assert_eq!(
        b.on_result(id, SearchOutcome::Found(r(12, 3, 5))),
        Some(ClientMsg::ScrollTo {
            term: t(),
            at: p(12, 3)
        })
    );
}

#[test]
fn visible_request_follows_viewport_changes() {
    let mut b = bar();
    let rows = [p(19, 0), p(19, 5), p(20, 0)];
    assert_eq!(b.visible_request(&rows, 5), None, "no query");
    type_query(&mut b, "a");
    let Some(ClientMsg::SearchVisible {
        term,
        request,
        query,
        within,
    }) = b.visible_request(&rows, 5)
    else {
        panic!("expected a visible request");
    };
    assert_eq!(term, t());
    assert_eq!(query.pattern, "a");
    assert_eq!(within, PosRange::new(p(19, 0), p(20, 4)));
    assert_eq!(b.visible_request(&rows, 5), None, "unchanged");
    // Scrolled while the first is in flight: wait for its answer.
    let moved = [p(18, 0), p(19, 0), p(19, 5)];
    assert_eq!(b.visible_request(&moved, 5), None, "one in flight");
    b.on_matches(request, &[r(19, 1, 1)]);
    assert_eq!(b.visible, [r(19, 1, 1)], "positions stay valid");
    let Some(ClientMsg::SearchVisible {
        request, within, ..
    }) = b.visible_request(&moved, 5)
    else {
        panic!("the viewport moved");
    };
    assert_eq!(within, PosRange::new(p(18, 0), p(19, 9)));
    b.on_matches(request, &[]);
    assert_eq!(b.visible.len(), 0);
    assert_eq!(b.visible_request(&moved, 5), None, "unchanged");
    // A width change is a new viewport.
    let Some(ClientMsg::SearchVisible { within, .. }) = b.visible_request(&moved, 8) else {
        panic!("the width changed");
    };
    assert_eq!(within.end, p(19, 12));
    // No rows, no request.
    assert_eq!(b.visible_request(&[], 8), None);
}

#[test]
fn changed_rows_ask_for_the_visible_matches_again() {
    let mut b = bar();
    let rows = [p(19, 0), p(20, 0)];
    type_query(&mut b, "a");
    let Some(ClientMsg::SearchVisible { request, .. }) = b.visible_request(&rows, 5) else {
        panic!("expected a visible request");
    };
    b.on_matches(request, &[r(19, 0, 0)]);
    assert_eq!(b.visible_request(&rows, 5), None, "unchanged");
    // A program rewrote rows on screen: the same viewport is asked again.
    b.rows_changed();
    let Some(ClientMsg::SearchVisible { request, .. }) = b.visible_request(&rows, 5) else {
        panic!("rows changed: a new request");
    };
    b.rows_changed();
    assert_eq!(b.visible_request(&rows, 5), None, "one in flight");
    // The answer an update overtook is still newer than what is shown; the
    // next frame asks again for the update.
    b.on_matches(request, &[r(20, 1, 1)]);
    assert_eq!(b.visible, [r(20, 1, 1)]);
    let Some(ClientMsg::SearchVisible { request, .. }) = b.visible_request(&rows, 5) else {
        panic!("the update after the request: asked again");
    };
    b.on_matches(request, &[]);
    assert_eq!(b.visible_request(&rows, 5), None, "settled");
}

#[test]
fn edges_start_at_the_last_row() {
    let rows = [p(10, 0), p(11, 0)];
    let e = SearchEdges::of(&rows).unwrap();
    assert_eq!(e.start, p(11, u32::MAX));
    // One row: its end.
    assert_eq!(SearchEdges::of(&rows[..1]).unwrap().start, p(10, u32::MAX));
    assert_eq!(SearchEdges::of(&[]), None);
}

#[test]
fn a_search_from_the_edge_that_finds_nothing_does_not_wrap_again() {
    for last in [SearchOutcome::NotFound, SearchOutcome::Gone] {
        for direction in [Modifiers::NONE, Modifiers::SHIFT] {
            let mut b = bar();
            let id = type_query(&mut b, "x");
            b.on_result(id, SearchOutcome::Found(r(18, 4, 4)));
            let (id, _) = searched(send(&mut b, &press_with(Key::Enter, direction)));
            let (id, q) = search_of(b.on_result(id, SearchOutcome::NotFound));
            assert_eq!(q.from, EDGE);
            // `Gone` from the edge: the screen switched since; the bar never searches the other one.
            assert_eq!(b.on_result(id, last.clone()), None, "{last:?}");
            assert_eq!((b.status, b.current), (SearchStatus::NotFound, None));
            assert_eq!(b.status.text(), "No matches");
            // A repeated answer to it sends nothing either.
            assert_eq!(b.on_result(id, SearchOutcome::NotFound), None);
        }
    }
}

#[test]
fn gone_after_a_current_match_wraps_once_from_the_edge() {
    let mut b = bar();
    let id = type_query(&mut b, "x");
    b.on_result(id, SearchOutcome::Found(r(18, 4, 4)));
    let (id, _) = searched(send(&mut b, &press_with(Key::Enter, Modifiers::SHIFT)));
    let (id, q) = search_of(b.on_result(id, SearchOutcome::Gone));
    assert_eq!((q.direction, q.from), (Direction::Forward, EDGE));
    assert_eq!((b.status, b.current), (SearchStatus::Searching, None));
    assert_eq!(
        b.on_result(id, SearchOutcome::Found(r(3, 0, 0))),
        Some(ClientMsg::ScrollTo {
            term: t(),
            at: p(3, 0)
        })
    );
    assert_eq!(b.status, SearchStatus::Found { wrapped: true });
}

#[test]
fn the_wrap_names_the_screen_the_search_started_on() {
    let alt = SearchEdges {
        start: Pos::new(ScreenView::Alternate, 4, u32::MAX),
    };
    let mut b = bar();
    let (id, q) = searched(send_at(&mut b, &KeyUnit::lone(&text("x")), alt));
    assert_eq!(q.from, at(alt.start));
    let (_, q) = search_of(b.on_result(id, SearchOutcome::NotFound));
    assert_eq!(q.from, SearchFrom::Edge(ScreenView::Alternate));

    // From a current match: its screen.
    let mut b = bar();
    let (id, _) = searched(send_at(&mut b, &KeyUnit::lone(&text("x")), alt));
    let found = PosRange::new(
        Pos::new(ScreenView::Alternate, 2, 1),
        Pos::new(ScreenView::Alternate, 2, 1),
    );
    b.on_result(id, SearchOutcome::Found(found));
    let (id, _) = searched(send(&mut b, &press_with(Key::Enter, Modifiers::NONE)));
    let (_, q) = search_of(b.on_result(id, SearchOutcome::NotFound));
    assert_eq!(q.from, SearchFrom::Edge(ScreenView::Alternate));
}

#[test]
fn an_answer_to_a_superseded_search_sends_nothing() {
    let mut b = bar();
    let first = type_query(&mut b, "x");
    // Wrapped: the first search's id is superseded by the wrap's.
    let (wrap, _) = search_of(b.on_result(first, SearchOutcome::NotFound));
    assert_eq!(b.on_result(first, SearchOutcome::NotFound), None);
    assert_eq!(b.on_result(first, SearchOutcome::Gone), None);
    assert_eq!(b.status, SearchStatus::Searching);
    // Typed again: the wrap is superseded too.
    let next = type_query(&mut b, "y");
    assert_eq!(b.on_result(wrap, SearchOutcome::NotFound), None);
    assert_eq!(b.on_result(wrap, SearchOutcome::Found(r(5, 0, 0))), None);
    assert_eq!((b.status, b.current), (SearchStatus::Searching, None));
    let (_, q) = search_of(b.on_result(next, SearchOutcome::NotFound));
    assert_eq!((q.pattern.as_str(), q.from), ("xy", EDGE));
}
