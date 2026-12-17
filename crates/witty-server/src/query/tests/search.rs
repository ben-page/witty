//! Searches: a bad pattern, superseding, a refused or unprepared query, and a search from the edge.

use std::cell::Cell;
use std::time::Instant;

use witty_core::TerminalId;
use witty_protocol::{
    PatternKind, Pos, PosRange, SearchFrom, SearchOutcome, SearchQuery, ServerMsg, SpanKind,
};
use witty_term::{EventBatch, TermState};

use super::super::{Answer, Ask, Query};
use super::{Guard, query, run, with_history};

#[test]
fn a_bad_pattern_is_answered_before_the_lock() {
    let mut regex = SearchQuery::new(
        witty_protocol::WireText::try_new("(".to_owned()).expect("within the cap"),
        Pos::default(),
    );
    regex.kind = PatternKind::Regex;
    let mut q = query(Ask::Search {
        request: 1,
        query: regex.clone(),
    });
    assert!(
        matches!(q.prepare(), Some(Answer::Search(SearchOutcome::BadPattern(m))) if !m.is_empty())
    );
    let within = PosRange::default();
    for pattern in [
        regex,
        SearchQuery::new(
            witty_protocol::WireText::try_new(String::new()).expect("within the cap"),
            Pos::default(),
        ),
    ] {
        let mut q = query(Ask::Visible {
            request: 2,
            query: pattern,
            within,
        });
        assert_eq!(q.prepare(), Some(Answer::Matches(Vec::new())));
    }
}

#[test]
fn only_a_newer_query_of_the_same_kind_and_terminal_supersedes() {
    let on = |t: u64, ask: Ask| Query::new(TerminalId::from(t), None, ask, usize::MAX);
    let search = |t, request| {
        on(
            t,
            Ask::Search {
                request,
                query: SearchQuery::new(
                    witty_protocol::WireText::try_new("x".to_owned()).expect("within the cap"),
                    Pos::default(),
                ),
            },
        )
    };
    let visible = |t, request| {
        on(
            t,
            Ask::Visible {
                request,
                query: SearchQuery::new(
                    witty_protocol::WireText::try_new("x".to_owned()).expect("within the cap"),
                    Pos::default(),
                ),
                within: PosRange::default(),
            },
        )
    };
    let text = |t| {
        on(
            t,
            Ask::Text {
                range: PosRange::default(),
                block: false,
            },
        )
    };
    let span = |t| {
        on(
            t,
            Ask::Span {
                request: 9,
                at: Pos::default(),
                kind: SpanKind::Word,
                word_chars: String::new(),
            },
        )
    };
    assert!(search(1, 2).supersedes(&search(1, 1)));
    assert!(visible(1, 2).supersedes(&visible(1, 1)));
    assert!(!search(2, 2).supersedes(&search(1, 1)), "another terminal");
    assert!(!visible(1, 2).supersedes(&search(1, 1)));
    assert!(!search(1, 2).supersedes(&visible(1, 1)));
    assert!(
        !text(1).supersedes(&text(1)),
        "selections are never superseded"
    );
    assert!(span(1).supersedes(&span(1)));
    assert!(!span(2).supersedes(&span(1)));
    assert!(!search(1, 2).supersedes(&span(1)));
    assert!(!span(1).supersedes(&search(1, 2)));
    assert!(!text(1).supersedes(&span(1)));
    assert!(!span(1).supersedes(&text(1)));
}

#[test]
fn a_refused_query_is_answered_empty() {
    let refused = |ask| Query::new(TerminalId::from(3), None, ask, usize::MAX);
    let q = refused(Ask::Search {
        request: 4,
        query: SearchQuery::new(
            witty_protocol::WireText::try_new("x".to_owned()).expect("within the cap"),
            Pos::default(),
        ),
    });
    assert!(q.state().is_none());
    assert_eq!(
        q.reply(q.empty()),
        (
            ServerMsg::SearchResult {
                term: TerminalId::from(3).into(),
                request: 4,
                outcome: SearchOutcome::Gone,
            },
            None
        )
    );
    let q = refused(Ask::Visible {
        request: 5,
        query: SearchQuery::new(
            witty_protocol::WireText::try_new("x".to_owned()).expect("within the cap"),
            Pos::default(),
        ),
        within: PosRange::default(),
    });
    assert_eq!(
        q.reply(q.empty()).0,
        ServerMsg::SearchMatches {
            term: TerminalId::from(3).into(),
            request: 5,
            matches: witty_protocol::WireVec::cut(Vec::new()),
        }
    );
    let q = refused(Ask::Span {
        request: 6,
        at: Pos::default(),
        kind: SpanKind::Word,
        word_chars: String::new(),
    });
    assert_eq!(
        q.reply(q.empty()).0,
        ServerMsg::Span {
            term: TerminalId::from(3).into(),
            request: 6,
            range: None,
        }
    );
    let q = refused(Ask::Text {
        range: PosRange::default(),
        block: false,
    });
    assert_eq!(
        q.reply(q.empty()).0,
        ServerMsg::SelectedText {
            text: witty_protocol::WireText::default()
        }
    );
}

#[test]
fn an_unprepared_search_is_answered_empty_without_compiling() {
    let state = TermState::new(1, 1, 0);
    let mut q = query(Ask::Search {
        request: 1,
        query: SearchQuery::new(
            witty_protocol::WireText::try_new("x".to_owned()).expect("within the cap"),
            Pos::default(),
        ),
    });
    let live = Cell::new(0);
    assert_eq!(
        q.step(&Guard::take(&state, &live)),
        Some(Answer::Search(SearchOutcome::Gone))
    );
    let mut q = query(Ask::Visible {
        request: 2,
        query: SearchQuery::new(
            witty_protocol::WireText::try_new("x".to_owned()).expect("within the cap"),
            Pos::default(),
        ),
        within: PosRange::default(),
    });
    live.set(0);
    assert_eq!(
        q.step(&Guard::take(&state, &live)),
        Some(Answer::Matches(Vec::new()))
    );
}

#[test]
fn a_search_from_the_edge_finds_the_oldest_cell_and_answers_gone_on_the_other_screen() {
    let mut state = with_history(2000);
    let oldest = state.oldest();
    let from_edge = |screen| {
        let mut q = SearchQuery::new(
            witty_protocol::WireText::try_new("line".to_owned()).expect("within the cap"),
            Pos::default(),
        );
        q.from = SearchFrom::Edge(screen);
        q.direction = witty_protocol::Direction::Forward;
        Ask::Search {
            request: 1,
            query: q,
        }
    };
    let found = PosRange::new(oldest, Pos::new(oldest.screen, oldest.line, 3));
    let mut q = query(from_edge(witty_protocol::ScreenView::Primary));
    assert_eq!(
        run(&mut q, &state).0,
        Answer::Search(SearchOutcome::Found(found))
    );
    // The alternate screen is active: the primary screen's edge is not searched.
    state.feed(b"\x1b[?1049h", Instant::now(), &mut EventBatch::new());
    let mut q = query(from_edge(witty_protocol::ScreenView::Primary));
    assert_eq!(run(&mut q, &state).0, Answer::Search(SearchOutcome::Gone));
}
