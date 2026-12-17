//! A search, run in steps: each step scans one bounded chunk under the terminal's lock and either
//! answers or leaves a resume point for the next. A resume point that output has evicted does not
//! answer `Gone`: a forward search goes on from the oldest row, a backward one is `NotFound`.

use witty_protocol::{Direction, Pos, SearchFrom, SearchOutcome, SearchQuery};
use witty_term::{Chunk, QueryError, Search, TermState};

use super::{Answer, MAX_SEARCH_RESTARTS, QUERY_BUDGET_ROWS};

/// A compiled search and where it has got to.
pub(super) struct Searching {
    search: Search,
    direction: Direction,
    /// Where the scan starts while there is no resume point: the query's own start, or the edge
    /// after a restart.
    from: SearchFrom,
    /// Where the last step stopped; `None` until a step answers `More`.
    pub(super) resume: Option<Pos>,
    /// The restarts from the edge so far.
    restarts: usize,
}

impl Searching {
    pub(super) fn new(search: Search, query: &SearchQuery) -> Self {
        Self {
            search,
            direction: query.direction,
            from: query.from,
            resume: None,
            restarts: 0,
        }
    }

    /// One chunk, or two when the resume point was evicted and the search restarts. `Some` when
    /// that answers the search.
    pub(super) fn step(&mut self, state: &TermState) -> Option<Answer> {
        let mut chunk = state.search_chunk(&self.search, self.start(), QUERY_BUDGET_ROWS);
        // A resume point eviction took: nothing older than it is held, so a forward search goes
        // on from the oldest row (a bounded number of times) and a backward one has nothing left.
        // Any other error is `Gone`.
        if let (Err(QueryError::Gone), Some(at)) = (&chunk, self.resume) {
            if self.direction == Direction::Backward || self.restarts >= MAX_SEARCH_RESTARTS {
                return Some(Answer::Search(SearchOutcome::NotFound));
            }
            self.from = SearchFrom::Edge(at.screen);
            self.resume = None;
            self.restarts += 1;
            chunk = state.search_chunk(&self.search, self.start(), QUERY_BUDGET_ROWS);
        }
        match chunk {
            Ok(Chunk::Done(Some(range))) => Some(Answer::Search(SearchOutcome::Found(range))),
            Ok(Chunk::Done(None)) => Some(Answer::Search(SearchOutcome::NotFound)),
            Ok(Chunk::More(at)) => {
                self.resume = Some(at);
                None
            }
            Err(_) => Some(Answer::Search(SearchOutcome::Gone)),
        }
    }

    /// Where the next scan starts.
    fn start(&self) -> SearchFrom {
        self.resume.map_or(self.from, SearchFrom::At)
    }
}
