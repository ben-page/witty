//! A search whose resume point is evicted between two steps goes on or ends; it does not answer
//! `Gone`, which is for a start the terminal no longer holds.

use std::cell::Cell;
use std::time::Instant;

use witty_protocol::{
    Direction, Pos, PosRange, ScreenView, SearchFrom, SearchOutcome, SearchQuery, WireText,
};
use witty_term::{EventBatch, TermState};

use super::super::{Answer, Ask, MAX_SEARCH_RESTARTS, Query};
use super::{Guard, query, run, with_history};

/// Feeds `rows` filler lines, none holding the needle.
fn flood(state: &mut TermState, rows: usize) {
    let mut events = EventBatch::new();
    for _ in 0..rows {
        state.feed(b"filler\r\n", Instant::now(), &mut events);
    }
}

fn feed(state: &mut TermState, bytes: &[u8]) {
    state.feed(bytes, Instant::now(), &mut EventBatch::new());
}

fn search(pattern: &str, from: SearchFrom, direction: Direction) -> Query {
    let mut q = SearchQuery::new(
        WireText::try_new(pattern.to_owned()).expect("within the cap"),
        Pos::default(),
    );
    q.from = from;
    q.direction = direction;
    query(Ask::Search {
        request: 1,
        query: q,
    })
}

/// One step under a lock of its own.
fn step(q: &mut Query, state: &TermState) -> Option<Answer> {
    let live = Cell::new(0);
    q.step(&Guard::take(state, &live))
}

fn found(range: PosRange) -> Answer {
    Answer::Search(SearchOutcome::Found(range))
}

/// What a fresh forward search for the needle finds from the edge of the primary screen.
fn fresh(state: &TermState) -> Answer {
    let mut q = search(
        "needle",
        SearchFrom::Edge(ScreenView::Primary),
        Direction::Forward,
    );
    run(&mut q, state).0
}

#[test]
fn a_forward_search_whose_resume_point_is_evicted_goes_on_from_the_oldest_row() {
    let mut state = with_history(2000);
    feed(&mut state, b"needle\r\nfiller\r\nfiller\r\n");
    let mut q = search(
        "needle",
        SearchFrom::Edge(ScreenView::Primary),
        Direction::Forward,
    );
    assert_eq!(q.prepare(), None);
    assert_eq!(step(&mut q, &state), None, "the needle is past one chunk");
    flood(&mut state, 600);
    let expected = fresh(&state);
    assert!(matches!(expected, Answer::Search(SearchOutcome::Found(_))));
    let mut answer = None;
    for _ in 0..10 {
        answer = step(&mut q, &state);
        if answer.is_some() {
            break;
        }
    }
    assert_eq!(answer, Some(expected));
}

#[test]
fn a_match_in_the_oldest_row_after_the_eviction_is_found() {
    let mut state = with_history(2000);
    feed(&mut state, b"needle\r\n");
    flood(&mut state, 100);
    let mut q = search(
        "needle",
        SearchFrom::Edge(ScreenView::Primary),
        Direction::Forward,
    );
    assert_eq!(q.prepare(), None);
    assert_eq!(step(&mut q, &state), None, "the needle is past one chunk");
    // Flood until the needle's row is the oldest held: the resume point is long gone.
    let mut at_oldest = false;
    for _ in 0..2000 {
        flood(&mut state, 1);
        if matches!(fresh(&state), Answer::Search(SearchOutcome::Found(r)) if r.start == state.oldest())
        {
            at_oldest = true;
            break;
        }
    }
    assert!(at_oldest, "the needle reached the oldest row");
    let oldest = state.oldest();
    let mut answer = None;
    for _ in 0..10 {
        answer = step(&mut q, &state);
        if answer.is_some() {
            break;
        }
    }
    assert_eq!(
        answer,
        Some(found(PosRange::new(
            oldest,
            Pos::new(oldest.screen, oldest.line, 5)
        )))
    );
}

/// The text of the oldest held row.
fn oldest_text(state: &TermState) -> String {
    let mut out = String::new();
    let end = Pos::new(state.oldest().screen, state.oldest().line, u32::MAX);
    let _more = state
        .text_chunk(PosRange::new(state.oldest(), end), false, 1, &mut out)
        .expect("the oldest row is held");
    out.trim().to_owned()
}

#[test]
fn a_backward_search_whose_resume_point_is_evicted_is_not_found() {
    let mut state = with_history(2000);
    let text = oldest_text(&state);
    assert!(text.starts_with("line "), "{text}");
    let mut q = search(
        &text,
        SearchFrom::Edge(ScreenView::Primary),
        Direction::Backward,
    );
    assert_eq!(q.prepare(), None);
    assert_eq!(
        step(&mut q, &state),
        None,
        "the oldest row is past one chunk"
    );
    flood(&mut state, 600);
    assert_eq!(
        step(&mut q, &state),
        Some(Answer::Search(SearchOutcome::NotFound))
    );
}

#[test]
fn the_querys_own_from_evicted_is_still_gone() {
    let mut state = with_history(2000);
    let from = state.oldest();
    let mut q = search("needle", SearchFrom::At(from), Direction::Forward);
    assert_eq!(q.prepare(), None);
    flood(&mut state, 600);
    assert_eq!(
        step(&mut q, &state),
        Some(Answer::Search(SearchOutcome::Gone))
    );
}

#[test]
fn a_resume_point_on_a_screen_left_answers_gone() {
    let mut state = with_history(2000);
    let mut q = search(
        "needle",
        SearchFrom::Edge(ScreenView::Primary),
        Direction::Backward,
    );
    assert_eq!(q.prepare(), None);
    assert_eq!(step(&mut q, &state), None);
    feed(&mut state, b"\x1b[?1049h");
    assert_eq!(
        step(&mut q, &state),
        Some(Answer::Search(SearchOutcome::Gone))
    );
}

#[test]
fn a_resume_point_evicted_on_a_screen_left_answers_gone() {
    let mut state = with_history(2000);
    let mut q = search(
        "needle",
        SearchFrom::Edge(ScreenView::Primary),
        Direction::Backward,
    );
    assert_eq!(q.prepare(), None);
    assert_eq!(step(&mut q, &state), None);
    flood(&mut state, 600);
    feed(&mut state, b"\x1b[?1049h");
    assert_eq!(
        step(&mut q, &state),
        Some(Answer::Search(SearchOutcome::Gone))
    );
}

#[test]
fn a_forward_search_never_restarts_on_the_other_screen() {
    let mut state = with_history(2000);
    let mut q = search(
        "needle",
        SearchFrom::Edge(ScreenView::Primary),
        Direction::Forward,
    );
    assert_eq!(q.prepare(), None);
    assert_eq!(step(&mut q, &state), None);
    flood(&mut state, 600);
    feed(&mut state, b"\x1b[?1049h");
    assert_eq!(
        step(&mut q, &state),
        Some(Answer::Search(SearchOutcome::Gone))
    );
}

#[test]
fn a_flood_ends_the_search_after_the_restart_cap() {
    let mut state = with_history(2000);
    let mut q = search(
        "needle",
        SearchFrom::Edge(ScreenView::Primary),
        Direction::Forward,
    );
    assert_eq!(q.prepare(), None);
    let mut answer = None;
    let mut steps = 0;
    for _ in 0..50 {
        steps += 1;
        answer = step(&mut q, &state);
        if answer.is_some() {
            break;
        }
        flood(&mut state, 600);
    }
    assert_eq!(answer, Some(Answer::Search(SearchOutcome::NotFound)));
    assert_eq!(steps, MAX_SEARCH_RESTARTS + 2);
}
