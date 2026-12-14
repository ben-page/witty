//! Where a search starts ([`SearchEdges`]) and what the bar says about the last
//! search ([`SearchStatus`]): the match model, away from the bar that keeps it.

use jetty_protocol::Pos;

/// Where searches start, from the terminal's view. A search wraps from the
/// edge of the text (`SearchFrom::Edge`), which the server knows: the bar
/// needs no position for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchEdges {
    /// Where typing starts: the viewport's last row, past its last cell (so a
    /// backward search includes that cell).
    pub start: Pos,
}

impl SearchEdges {
    /// The edges of a view whose rows start at `row_starts`; `None` for a view
    /// with no rows.
    #[must_use]
    pub fn of(row_starts: &[Pos]) -> Option<Self> {
        let last = row_starts.last()?;
        Some(Self {
            start: Pos::new(last.screen, last.line, u32::MAX),
        })
    }
}

/// What the bar says about the last search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchStatus {
    /// Nothing to say: the query is empty, or the current match is gone.
    Idle,
    /// A search is on its way.
    Searching,
    /// The current match was found; `wrapped` when the search went past the
    /// edge of the text and started again from the other end.
    Found {
        /// The search wrapped.
        wrapped: bool,
    },
    /// Nothing matches.
    NotFound,
    /// The pattern is not a valid regular expression.
    BadQuery,
}

impl SearchStatus {
    /// The words the bar shows for this status; empty when it shows none.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Found { wrapped: true } => "Wrapped",
            Self::NotFound => "No matches",
            Self::BadQuery => "Invalid pattern",
            Self::Idle | Self::Searching | Self::Found { wrapped: false } => "",
        }
    }
}
