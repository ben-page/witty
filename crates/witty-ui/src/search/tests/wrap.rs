use super::*;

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
