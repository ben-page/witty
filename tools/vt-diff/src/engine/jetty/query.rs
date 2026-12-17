//! Case-format queries answered through jetty-vt's public query API.

use jetty_vt::{
    Direction, PatternKind, Point, Position, QueryError, Search, SearchFrom, SearchStep, SpanStep,
    TextProgress, TextRange, TextShape,
};

use super::{JettyVt, QUERY_BUDGET};
use crate::spec::{At, Query, QueryResult, SearchStart};

/// The answer to `query`, or `None` when a position cannot be resolved or the engine reports an error.
pub(super) fn answer(engine: &JettyVt, query: &Query) -> Option<QueryResult> {
    let term = &engine.term;
    let position = |at: &At| -> Option<Position> {
        match at {
            At::Cell(row, col) => term.position_at(Point {
                row: *row,
                col: u16::try_from(*col).unwrap_or(u16::MAX),
            }),
            At::Mark(name) => engine.marks.get(name).copied(),
        }
    };
    let point = |position: Position| {
        term.locate(position)
            .map(|at| (at.row, usize::from(at.col)))
    };
    let range = |range: TextRange| Some(QueryResult::Range(point(range.start)?, point(range.end)?));
    let result: Result<Option<QueryResult>, QueryError> = match query {
        Query::Text { from, to, block } => {
            let shape = if *block {
                TextShape::Block
            } else {
                TextShape::Stream
            };
            let (mut from, mut to) = (position(from)?, position(to)?);
            let mut text = String::new();
            loop {
                match term.text(from, to, shape, QUERY_BUDGET, &mut text) {
                    Ok(TextProgress::More {
                        from: next,
                        to: end,
                    }) => (from, to) = (next, end),
                    Ok(_) => break Ok(Some(QueryResult::Text(text))),
                    Err(error) => break Err(error),
                }
            }
        }
        Query::Search {
            pattern,
            from,
            backward,
            regex,
            case,
        } => {
            let kind = if *regex {
                PatternKind::Regex
            } else {
                PatternKind::Literal
            };
            let search = Search::new(pattern, kind, *case).ok()?;
            let direction = if *backward {
                Direction::Backward
            } else {
                Direction::Forward
            };
            let mut start = match from {
                SearchStart::At(at) => SearchFrom::At(position(at)?),
                SearchStart::Edge => SearchFrom::Edge(term.screen_kind()),
                SearchStart::Past(row) => SearchFrom::At(past_the_row(engine, *row)?),
            };
            loop {
                match term.search(&search, start, direction, QUERY_BUDGET) {
                    Ok(SearchStep::More(next)) => start = SearchFrom::At(next),
                    Ok(SearchStep::Found(found)) => break Ok(range(found)),
                    Ok(_) => break Ok(Some(QueryResult::None)),
                    Err(error) => break Err(error),
                }
            }
        }
        Query::Span {
            kind,
            at,
            word_chars,
        } => term
            // Unbounded, as the engines it is compared with are.
            .span(position(at)?, *kind, word_chars, usize::MAX)
            .map(|step| match step {
                SpanStep::Done(found) => range(found),
                SpanStep::More(_) => None,
            }),
        Query::Prompt { from, backward } => {
            let direction = if *backward {
                Direction::Backward
            } else {
                Direction::Forward
            };
            term.prompt(position(from)?, direction).map(|found| {
                Some(
                    found
                        .and_then(point)
                        .map_or(QueryResult::None, QueryResult::Point),
                )
            })
        }
        Query::CommandOutput { at } => term
            .command_output(position(at)?)
            .map(|found| Some(found.and_then(range).unwrap_or(QueryResult::None))),
    };
    result.ok().flatten()
}

/// One past the last cell of `row`, a row that ends its line: a row that wraps has no such position (the next
/// offset is on the next row), so it is `None`.
fn past_the_row(engine: &JettyVt, row: i64) -> Option<Position> {
    let term = &engine.term;
    let last = term.position_at(Point {
        row,
        col: term.size().cols().checked_sub(1)?,
    })?;
    let past = Position::new(last.screen(), last.line(), last.offset().checked_add(1)?);
    let on_row = term.locate(past).is_some_and(|at| at.row == row);
    on_row.then_some(past)
}
