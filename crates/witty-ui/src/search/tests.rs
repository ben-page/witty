//! The search bar's shared fixtures. `input` covers typing and stepping,
//! `replies` checks search results and `wrap` covers crossing an edge.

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

mod input;
mod replies;
mod wrap;
