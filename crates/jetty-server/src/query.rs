//! A window's query of a terminal's text: a selection, the word or line around a position, a
//! search, the matches in a range, the link under a position.
//!
//! The router hands a query to the asking window's session thread (`crate::session`), which runs
//! it in steps: [`Query::prepare`] does what needs no lock (compiling a pattern), then each
//! [`Query::step`] takes the terminal's lock once. A text, search or matches step reads at most
//! [`QUERY_BUDGET_ROWS`] rows, so the PTY reader is never kept waiting for a whole range; a span
//! is answered in one step (see the constant for its rows). Between steps the session looks at
//! its other inputs. A search's resume point that output has evicted does not answer `Gone`:
//! a forward search goes on from the oldest row, a backward one is `NotFound`.

use jetty_core::TerminalId;
use jetty_protocol::{
    Direction, MAX_VISIBLE_MATCHES, Pos, PosRange, SearchFrom, SearchOutcome, SearchQuery,
    ServerMsg, SpanKind, WireText, WireVec,
};
use jetty_term::ports::SharedTerm;
use jetty_term::{Chunk, LineText, QueryError, Search, SearchError, TermState};

use crate::copy::selected_text_reply;

mod link;

pub(crate) use link::{LinkContext, host_is_remote};

/// The rows a text, search or matches step reads under one lock. A word span reads up to this
/// many plus one on each side (to tell whether the word goes on); a line span reads its whole
/// logical line, however long.
pub(crate) const QUERY_BUDGET_ROWS: usize = 512;

/// The most times one forward search restarts from the oldest row after output evicted its resume
/// point. Queries are answered in order, so a search with no bound would hold back the window's
/// later queries while output outruns the step. A restart happens only when output outran the
/// scan, so a few let a burst pass; one more stale resume answers `NotFound`.
pub(crate) const MAX_SEARCH_RESTARTS: usize = 4;

/// What a window asked of one of its terminals.
pub(crate) enum Ask {
    /// The text between positions, which name the same text however much has scrolled since.
    Text { range: PosRange, block: bool },
    /// The word or line around a position.
    Span {
        request: u32,
        at: Pos,
        kind: SpanKind,
        word_chars: String,
    },
    /// The next match of a pattern.
    Search { request: u32, query: SearchQuery },
    /// The matches of a pattern that start in a range.
    Visible {
        request: u32,
        query: SearchQuery,
        within: PosRange,
    },
    /// The link under a position, resolved with what the router knows of the terminal.
    Link {
        request: u32,
        at: Pos,
        context: LinkContext,
    },
}

/// A query's answer, before it is put in a message ([`Query::reply`]).
#[derive(Debug, PartialEq)]
pub(crate) enum Answer {
    Text(String),
    Span(Option<PosRange>),
    Search(SearchOutcome),
    Matches(Vec<PosRange>),
    /// The link found, not yet resolved: that happens after the lock, in [`Query::reply`].
    Link(Option<link::Found>),
}

/// What is left of a query: its next step.
enum Work {
    /// Reading the text from `next` to `last`, appended to `out`.
    Text {
        next: Pos,
        last: Pos,
        block: bool,
        out: String,
    },
    Span {
        at: Pos,
        kind: SpanKind,
        word_chars: String,
    },
    /// The pattern is not compiled yet.
    Search { query: SearchQuery },
    /// Searching on from `from`. `resumed` once a step has answered `More`, so `from` is a
    /// resume point and not the query's own start; `restarts` counts the restarts from the edge.
    Searching {
        search: Search,
        from: SearchFrom,
        direction: Direction,
        resumed: bool,
        restarts: usize,
    },
    /// The pattern is not compiled yet.
    Visible {
        query: SearchQuery,
        within: PosRange,
    },
    /// Collecting the matches from `next` to `end` in `out`.
    Matching {
        search: Search,
        next: Pos,
        end: Pos,
        out: Vec<PosRange>,
    },
    /// Looking up the link at `at`; `scratch` holds the line's text.
    Link {
        at: Pos,
        context: LinkContext,
        scratch: LineText,
    },
}

/// The kinds of query, for superseding and empty answers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Text,
    Span,
    Search,
    Visible,
    Link,
}

/// One query of a terminal, as the router hands it to the asking window's session.
pub(crate) struct Query {
    term: TerminalId,
    /// The answer's `request` (0 for a selection, which has none).
    request: u32,
    /// The terminal's state; `None` when the router refused the query (not the window's
    /// terminal, or taking the handle panicked): it is answered empty.
    state: Option<SharedTerm>,
    /// Longest selection answered in full.
    limit: usize,
    /// Bytes of text the query held when handed over, for the window's queue budget.
    held: usize,
    work: Work,
}

impl Query {
    /// `ask` of terminal `term`, read from `state` (`None`: refused, answered empty); a selection
    /// longer than `limit` bytes is answered empty with a notice.
    pub(crate) fn new(term: TerminalId, state: Option<SharedTerm>, ask: Ask, limit: usize) -> Self {
        let (request, held, work) = match ask {
            Ask::Text { range, block } => (0, 0, text(range, block)),
            Ask::Span {
                request,
                at,
                kind,
                word_chars,
            } => (
                request,
                word_chars.len(),
                Work::Span {
                    at,
                    kind,
                    word_chars,
                },
            ),
            Ask::Search { request, query } => {
                (request, query.pattern.len(), Work::Search { query })
            }
            Ask::Visible {
                request,
                query,
                within,
            } => (
                request,
                query.pattern.len(),
                Work::Visible { query, within },
            ),
            Ask::Link {
                request,
                at,
                context,
            } => (
                request,
                context.held(),
                Work::Link {
                    at,
                    context,
                    scratch: LineText::default(),
                },
            ),
        };
        Self {
            term,
            request,
            state,
            limit,
            held,
            work,
        }
    }

    pub(crate) fn term(&self) -> TerminalId {
        self.term
    }

    /// The terminal's state, `None` for a query the router refused.
    pub(crate) fn state(&self) -> Option<&SharedTerm> {
        self.state.as_ref()
    }

    /// Lets go of the terminal's state: the query is answered empty in its turn, as a refused one.
    pub(crate) fn drop_state(&mut self) {
        self.state = None;
    }

    /// Bytes of text the query held when handed over.
    pub(crate) fn held(&self) -> usize {
        self.held
    }

    fn kind(&self) -> Kind {
        match self.work {
            Work::Text { .. } => Kind::Text,
            Work::Span { .. } => Kind::Span,
            Work::Search { .. } | Work::Searching { .. } => Kind::Search,
            Work::Visible { .. } | Work::Matching { .. } => Kind::Visible,
            Work::Link { .. } => Kind::Link,
        }
    }

    /// Whether this query, handed over after `older`, makes `older`'s answer useless: a search
    /// replaces an unanswered search of the same terminal, and a visible-match search one of its
    /// own kind. Selections, spans and links are never superseded: each is answered in its turn.
    pub(crate) fn supersedes(&self, older: &Query) -> bool {
        let kind = self.kind();
        self.term == older.term
            && kind == older.kind()
            && matches!(kind, Kind::Search | Kind::Visible)
    }

    /// The empty answer: for a query refused, superseded, whose step panicked,
    /// or never prepared. A search says `Gone`.
    pub(crate) fn empty(&self) -> Answer {
        match self.kind() {
            Kind::Text => Answer::Text(String::new()),
            Kind::Span => Answer::Span(None),
            Kind::Search => Answer::Search(SearchOutcome::Gone),
            Kind::Visible => Answer::Matches(Vec::new()),
            Kind::Link => Answer::Link(None),
        }
    }

    /// The messages that answer this query with `answer`: one, and for a selection over the limit
    /// an empty one followed by a notice. A found link is resolved here, after the terminal's lock.
    pub(crate) fn reply(&self, answer: Answer) -> (ServerMsg, Option<ServerMsg>) {
        let (term, request) = (self.term.into(), self.request);
        let msg = match answer {
            Answer::Text(text) => return selected_text_reply(text, self.limit),
            Answer::Span(range) => ServerMsg::Span {
                term,
                request,
                range,
            },
            Answer::Search(outcome) => ServerMsg::SearchResult {
                term,
                request,
                outcome,
            },
            // The search stops at `MAX_VISIBLE_MATCHES`, so nothing is cut here.
            Answer::Matches(matches) => ServerMsg::SearchMatches {
                term,
                request,
                matches: WireVec::cut(matches),
            },
            Answer::Link(found) => ServerMsg::Link {
                term,
                request,
                link: match (&self.work, found) {
                    (Work::Link { at, context, .. }, Some(found)) => {
                        link::resolve(found, *at, context)
                    }
                    _ => None,
                },
            },
        };
        (msg, None)
    }

    /// The work that needs no lock: compiling a pattern. `Some` when that answers the query (a
    /// bad pattern).
    pub(crate) fn prepare(&mut self) -> Option<Answer> {
        let compiled = match &self.work {
            Work::Search { query } => match Search::new(query) {
                Ok(search) => Work::Searching {
                    search,
                    from: query.from,
                    direction: query.direction,
                    resumed: false,
                    restarts: 0,
                },
                Err(SearchError::Pattern(why)) => {
                    return Some(Answer::Search(SearchOutcome::BadPattern(WireText::cut(
                        why,
                    ))));
                }
                Err(other) => {
                    return Some(Answer::Search(SearchOutcome::BadPattern(WireText::cut(
                        other.to_string(),
                    ))));
                }
            },
            // An empty pattern is a bad pattern; a bad pattern has no matches.
            Work::Visible { query, within } => match Search::new(query) {
                Ok(search) if !query.pattern.is_empty() => Work::Matching {
                    search,
                    next: within.start,
                    end: within.end,
                    out: Vec::new(),
                },
                _ => return Some(Answer::Matches(Vec::new())),
            },
            _ => return None,
        };
        self.work = compiled;
        None
    }

    /// One step under the terminal's lock (`state`), its rows bounded as [`QUERY_BUDGET_ROWS`]
    /// says. `Some` when that answers the query. A position the terminal no longer holds answers
    /// empty (`Gone` for a search's own start, but a search's resume point that eviction took goes
    /// on from the oldest row going forward, up to [`MAX_SEARCH_RESTARTS`], and is `NotFound`
    /// going backward); a selection stops once it is past its limit.
    pub(crate) fn step(&mut self, state: &TermState) -> Option<Answer> {
        match &mut self.work {
            Work::Text {
                next,
                last,
                block,
                out,
            } => {
                match state.text_chunk(PosRange::new(*next, *last), *block, QUERY_BUDGET_ROWS, out)
                {
                    Err(_) => Some(Answer::Text(String::new())),
                    // The caller answers a text over the limit with a notice.
                    Ok(Chunk::More(_)) if out.len() > self.limit => {
                        Some(Answer::Text(std::mem::take(out)))
                    }
                    Ok(Chunk::Done(())) => Some(Answer::Text(std::mem::take(out))),
                    Ok(Chunk::More(at)) => {
                        *next = at;
                        None
                    }
                }
            }
            Work::Span {
                at,
                kind,
                word_chars,
            } => Some(Answer::Span(
                state.span(*at, *kind, word_chars, QUERY_BUDGET_ROWS).ok(),
            )),
            Work::Link { at, scratch, .. } => Some(Answer::Link(link::find(state, *at, scratch))),
            Work::Searching {
                search,
                from,
                direction,
                resumed,
                restarts,
            } => {
                let mut chunk = state.search_chunk(search, *from, QUERY_BUDGET_ROWS);
                // A resume point eviction took: nothing older than it is held, so a forward
                // search goes on from the oldest row (a bounded number of times) and a backward
                // one has nothing left. Any other error is `Gone`.
                if let (Err(QueryError::Gone), true, SearchFrom::At(at)) = (&chunk, *resumed, *from)
                {
                    if *direction == Direction::Backward || *restarts >= MAX_SEARCH_RESTARTS {
                        return Some(Answer::Search(SearchOutcome::NotFound));
                    }
                    *from = SearchFrom::Edge(at.screen);
                    *resumed = false;
                    *restarts += 1;
                    chunk = state.search_chunk(search, *from, QUERY_BUDGET_ROWS);
                }
                match chunk {
                    Ok(Chunk::Done(Some(range))) => {
                        Some(Answer::Search(SearchOutcome::Found(range)))
                    }
                    Ok(Chunk::Done(None)) => Some(Answer::Search(SearchOutcome::NotFound)),
                    Ok(Chunk::More(at)) => {
                        *from = SearchFrom::At(at);
                        *resumed = true;
                        None
                    }
                    Err(_) => Some(Answer::Search(SearchOutcome::Gone)),
                }
            }
            Work::Matching {
                search,
                next,
                end,
                out,
            } => match state.matches_chunk(
                search,
                *next,
                *end,
                MAX_VISIBLE_MATCHES,
                QUERY_BUDGET_ROWS,
                out,
            ) {
                Ok(Chunk::Done(())) => Some(Answer::Matches(std::mem::take(out))),
                Ok(Chunk::More(at)) => {
                    *next = at;
                    None
                }
                Err(_) => Some(Answer::Matches(Vec::new())),
            },
            // Not prepared (callers always `prepare` first): nothing is compiled under the
            // terminal's lock; the query is answered empty.
            Work::Search { .. } | Work::Visible { .. } => Some(self.empty()),
        }
    }
}

/// Reading `range`, given in either order, from its earlier end.
fn text(range: PosRange, block: bool) -> Work {
    let (next, last) = if range.start <= range.end {
        (range.start, range.end)
    } else {
        (range.end, range.start)
    };
    Work::Text {
        next,
        last,
        block,
        out: String::new(),
    }
}

#[cfg(test)]
pub(crate) mod tests;
