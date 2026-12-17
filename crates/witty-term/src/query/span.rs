//! Word and line selections in wire positions.

use witty_protocol::{Pos, PosRange, SpanKind};

use super::{QueryError, range_of};
use crate::term::TermState;
use crate::wire::{from_wire, span_kind};

/// The result of one step of a word or line selection.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum SpanStep {
    /// The whole selection.
    Done(PosRange),
    /// Continue with [`TermState::walk_word`].
    More(WordWalk),
}

/// A word selection in progress.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordWalk(witty_vt::WordWalk);

impl From<witty_vt::SpanStep> for SpanStep {
    fn from(step: witty_vt::SpanStep) -> Self {
        match step {
            witty_vt::SpanStep::Done(range) => Self::Done(range_of(range)),
            witty_vt::SpanStep::More(walk) => Self::More(WordWalk(walk)),
        }
    }
}

impl TermState {
    /// The word or line around `at`; `word_chars` are the punctuation characters that belong to words.
    ///
    /// A word is read within the `budget` rows centred on `at`'s row: a longer one returns [`SpanStep::More`].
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
        let span = self
            .term
            .span(from_wire(at), span_kind(kind), word_chars, budget)?;
        Ok(span.into())
    }

    /// Reads up to `budget` more rows of a word with the same `word_chars`.
    ///
    /// # Errors
    ///
    /// [`QueryError`] when the end is gone or on the other screen.
    pub fn walk_word(
        &self,
        walk: &WordWalk,
        word_chars: &str,
        budget: usize,
    ) -> Result<SpanStep, QueryError> {
        Ok(self.term.walk_word(&walk.0, word_chars, budget)?.into())
    }
}
