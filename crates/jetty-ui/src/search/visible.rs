//! The bar's visible matches: the request for every match in the viewport, its answer and when
//! the answer goes stale. They share the bar's private fields and its request ids
//! (`next_request`) with the one-match searches in `search.rs`.

use jetty_protocol::{ClientMsg, Direction, Pos, PosRange, SearchFrom};

use super::{SearchBar, SearchStatus};

/// What a visible-matches request covered: the viewport and the query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct VisibleKey {
    first: Pos,
    last: Pos,
    cols: u16,
    generation: u32,
}

/// The visible-matches request waiting for its answer.
#[derive(Clone, Copy, Debug)]
pub(super) struct VisibleInFlight {
    id: u32,
    /// The query's generation when it was sent.
    generation: u32,
}

impl SearchBar {
    /// The visible-matches request to send for a viewport whose rows start at
    /// `row_starts`, `cols` wide: one when the viewport, the query or the
    /// regex flag changed since the last, and none is waiting for its answer.
    pub fn visible_request(&mut self, row_starts: &[Pos], cols: u16) -> Option<ClientMsg> {
        if self.query().is_empty() || self.status == SearchStatus::BadQuery || cols == 0 {
            self.visible.clear();
            return None;
        }
        let (&first, &last) = (row_starts.first()?, row_starts.last()?);
        let pattern = self.pattern()?;
        let key = VisibleKey {
            first,
            last,
            cols,
            generation: self.generation,
        };
        if self.visible_sent == Some(key) || self.visible_in_flight.is_some() {
            return None;
        }
        let end = Pos::new(
            last.screen,
            last.line,
            last.offset.saturating_add(u32::from(cols - 1)),
        );
        let id = self.next_request();
        self.visible_sent = Some(key);
        self.visible_in_flight = Some(VisibleInFlight {
            id,
            generation: self.generation,
        });
        Some(ClientMsg::SearchVisible {
            term: self.term,
            request: id,
            query: self.query_from(pattern, SearchFrom::At(first), Direction::Forward),
            within: PosRange::new(first, end),
        })
    }

    /// Takes the answer to a visible-matches request; ignored unless it
    /// answers the latest one for the current query. An answer that rows
    /// changed after is still shown (it is newer than what is), and the next
    /// frame asks again.
    pub fn on_matches(&mut self, id: u32, matches: &[PosRange]) {
        let Some(sent) = self.visible_in_flight.filter(|f| f.id == id) else {
            return;
        };
        self.visible_in_flight = None;
        if sent.generation != self.generation {
            // For an older query: the next frame asks again.
            return;
        }
        self.visible.clear();
        self.visible.extend_from_slice(matches);
    }

    /// Rows on the bar's terminal's screen changed: the visible matches are
    /// asked for again at the next frame (once the one in flight, if any,
    /// is answered), even for the same viewport.
    pub fn rows_changed(&mut self) {
        self.visible_sent = None;
    }
}
