//! Search requests and their answers.

use crate::positions::{Pos, PosRange, ScreenView};
use crate::{MAX_SEARCH_ERROR, MAX_SEARCH_PATTERN, WireText};
use serde::{Deserialize, Serialize};

/// How a search pattern is read.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PatternKind {
    /// The pattern is the text to find.
    #[default]
    Literal,
    /// The pattern is a regular expression.
    Regex,
}

/// Whether letter case matters to a search.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaseMode {
    /// Case matters.
    Sensitive,
    /// Case does not matter.
    Insensitive,
    /// Case matters only when the pattern has an upper-case letter.
    #[default]
    Smart,
}

/// Which way a search runs from its starting position.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    /// Toward newer text.
    Forward,
    /// Toward older text.
    #[default]
    Backward,
}

/// Where a search starts.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchFrom {
    /// At a position, which the search excludes: a match begins after it going forward and before it going
    /// backward. A position past its row's last cell is after that cell, so a backward search includes the cell.
    At(Pos),
    /// At the edge of a screen's text, outside it: before its oldest cell going forward and after its newest going
    /// backward, so the search includes that cell. A screen that is not the active one answers `Gone`.
    Edge(ScreenView),
}

/// A search over a terminal's text.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SearchQuery {
    /// The pattern.
    pub pattern: WireText<MAX_SEARCH_PATTERN>,
    /// How `pattern` is read.
    pub kind: PatternKind,
    /// Whether case matters.
    pub case: CaseMode,
    /// Where the search starts: [`SearchFrom::At`] a position (a match begins after it going forward and before
    /// it going backward; past its row's last cell is after that cell), or [`SearchFrom::Edge`] of a screen's
    /// text (the end the direction starts at, so the cell there is included).
    pub from: SearchFrom,
    /// Which way to search.
    pub direction: Direction,
}

impl SearchQuery {
    /// A literal, smart-case, backward search for `pattern` [`At`](SearchFrom::At) `from`.
    #[must_use]
    pub fn new(pattern: WireText<MAX_SEARCH_PATTERN>, from: Pos) -> Self {
        Self {
            pattern,
            kind: PatternKind::default(),
            case: CaseMode::default(),
            from: SearchFrom::At(from),
            direction: Direction::default(),
        }
    }
}

/// The answer to a search.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub enum SearchOutcome {
    /// The next match.
    Found(PosRange),
    /// Nothing matches.
    #[default]
    NotFound,
    /// The query's `from` names text the terminal no longer holds.
    Gone,
    /// The pattern is not valid; the message says why (at most `MAX_SEARCH_ERROR` bytes).
    BadPattern(WireText<MAX_SEARCH_ERROR>),
}
