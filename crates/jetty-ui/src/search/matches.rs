//! Where a search starts and wraps ([`SearchEdges`]) and what the bar says about the last
//! search ([`SearchStatus`]): the match model, away from the bar that keeps it.

use jetty_protocol::Pos;

/// Where searches start and wrap, from the terminal's view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchEdges {
    /// Where typing starts: the viewport's last row, at its last cell.
    pub start: Pos,
    /// The newest text the client has seen: the last row of the latest live
    /// update, at its last cell. A backward search wraps from here.
    pub newest: Pos,
    /// The oldest position the terminal still holds. A forward search wraps
    /// from here.
    pub oldest: Pos,
}

impl SearchEdges {
    /// The edges of a view whose rows start at `row_starts`; `live_bottom`
    /// is the last row start of the latest live update (see
    /// [`crate::term_view::TermView::live_bottom`]), used only when it is on
    /// the viewport's screen. `None` for a view with no rows.
    #[must_use]
    pub fn of(row_starts: &[Pos], live_bottom: Option<Pos>, oldest: Pos) -> Option<Self> {
        let last = row_starts.last()?;
        let start = Pos::new(last.screen, last.line, u32::MAX);
        let newest = live_bottom
            .filter(|b| b.screen == last.screen)
            .map_or(start, |b| Pos::new(b.screen, b.line, u32::MAX));
        Some(Self {
            start,
            newest,
            oldest,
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
