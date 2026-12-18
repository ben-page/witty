use super::*;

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
