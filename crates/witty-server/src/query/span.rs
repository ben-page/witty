//! A span in progress, resumed under a fresh lock for each step.

use witty_protocol::{Pos, SpanKind};
use witty_term::{SpanStep, SpanWalk, TermState};

use super::{Answer, QUERY_BUDGET_ROWS};

pub(super) struct Span {
    at: Pos,
    kind: SpanKind,
    word_chars: String,
    walk: Option<SpanWalk>,
}

impl Span {
    pub(super) fn new(at: Pos, kind: SpanKind, word_chars: String) -> Self {
        Self {
            at,
            kind,
            word_chars,
            walk: None,
        }
    }

    pub(super) fn step(&mut self, state: &TermState) -> Option<Answer> {
        let step = match &self.walk {
            None => state.span(self.at, self.kind, &self.word_chars, QUERY_BUDGET_ROWS),
            Some(walk) => state.walk_span(walk, &self.word_chars, QUERY_BUDGET_ROWS),
        };
        match step {
            Ok(SpanStep::Done(range)) => Some(Answer::Span(Some(range))),
            Ok(SpanStep::More(walk)) => {
                self.walk = Some(walk);
                None
            }
            Ok(SpanStep::Missing) | Err(_) => Some(Answer::Span(None)),
        }
    }
}
