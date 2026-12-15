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
    /// The search was not run to an answer. The server answers `Gone` when:
    /// - the query's [`SearchFrom::At`] names text the terminal no longer holds;
    /// - its `from` is on the screen that is not active (an [`At`](SearchFrom::At) or an
    ///   [`Edge`](SearchFrom::Edge) of the other screen);
    /// - the search was partway through and the terminal has since switched screens, so where it
    ///   had got to is on the screen it left;
    /// - the server refused the query (the terminal is not in the asking window's workspace, or
    ///   taking its state panicked);
    /// - the terminal exited before the search was answered (a search partway through included);
    /// - a newer search of the same terminal superseded it before it was answered;
    /// - a step of the search, or an earlier query's step on the same terminal for this window,
    ///   panicked on the server, or reading that terminal for this window panicked earlier;
    /// - the window was closing, so its waiting queries were answered without a step.
    ///
    /// Where a search had got to that output has since pushed out of the scrollback is not
    /// `Gone`: a forward search goes on from the oldest row, a backward one answers
    /// [`NotFound`](Self::NotFound).
    Gone,
    /// The pattern is not valid; the message says why (at most `MAX_SEARCH_ERROR` bytes).
    BadPattern(WireText<MAX_SEARCH_ERROR>),
}
