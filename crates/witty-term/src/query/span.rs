//! Text and shell selections in wire positions.

use witty_protocol::{Pos, PosRange, SpanKind};

use super::{QueryError, range_of};
use crate::term::TermState;
use crate::wire::{SpanQuery, from_wire, span_kind};

/// The result of one step of a span request.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum SpanStep {
    /// The whole selection.
    Done(PosRange),
    /// The requested shell marks were absent or ambiguous.
    Missing,
    /// Continue with [`TermState::walk_span`].
    More(SpanWalk),
}

/// A selection in progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpanWalk(Walk);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Walk {
    Word(witty_vt::WordWalk),
    Marks(witty_vt::MarkWalk),
}

impl From<witty_vt::SpanStep> for SpanStep {
    fn from(step: witty_vt::SpanStep) -> Self {
        match step {
            witty_vt::SpanStep::Done(range) => Self::Done(range_of(range)),
            witty_vt::SpanStep::More(walk) => Self::More(SpanWalk(Walk::Word(walk))),
        }
    }
}

impl From<witty_vt::MarkStep> for SpanStep {
    fn from(step: witty_vt::MarkStep) -> Self {
        match step {
            witty_vt::MarkStep::Done(Some(range)) => Self::Done(range_of(range)),
            witty_vt::MarkStep::Done(None) => Self::Missing,
            witty_vt::MarkStep::More(walk) => Self::More(SpanWalk(Walk::Marks(walk))),
        }
    }
}

impl TermState {
    /// Text or a shell boundary around `at`. Words and marks can return
    /// [`SpanStep::More`] when the walk runs out of its `budget` of rows.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when `at` is gone or on the other screen.
    pub fn span(
        &self,
        at: Pos,
        kind: SpanKind,
        word_chars: &str,
        budget: usize,
    ) -> Result<SpanStep, QueryError> {
        let at = from_wire(at);
        match span_kind(kind) {
            SpanQuery::Text(kind) => Ok(self.term.span(at, kind, word_chars, budget)?.into()),
            SpanQuery::Marks(query) => Ok(self.term.mark_span(at, query, budget)?.into()),
        }
    }

    /// Reads up to `budget` more rows with the same `word_chars`.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when a required position is gone or on the other screen.
    pub fn walk_span(
        &self,
        walk: &SpanWalk,
        word_chars: &str,
        budget: usize,
    ) -> Result<SpanStep, QueryError> {
        match &walk.0 {
            Walk::Word(walk) => Ok(self.term.walk_word(walk, word_chars, budget)?.into()),
            Walk::Marks(walk) => Ok(self.term.walk_marks(walk, budget)?.into()),
        }
    }
}
