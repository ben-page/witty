//! Ordering a word that needs more than one turn with the next click and with a sync.

use std::time::Instant;
use witty_core::TerminalId;
use witty_protocol::{PosRange, ServerMsg, SpanKind};
use witty_term::ports::SharedTerm;
use witty_term::{EventBatch, TermState};

use crate::query::{Ask, Query};
use crate::session::test_support::{Fixture, fixture};

fn word(term: TerminalId, request: u32) -> (Query, ServerMsg) {
    let state = SharedTerm::new(TermState::new(20, 5, 5000));
    let start = state.with(|s| {
        s.feed(&vec![b'x'; 100_000], Instant::now(), &mut EventBatch::new());
        s.oldest()
    });
    let mut end = start;
    end.offset += 99_999;
    let ask = Ask::Span {
        request,
        at: start,
        kind: SpanKind::Word,
        word_chars: String::new(),
    };
    let answer = ServerMsg::Span {
        term: term.into(),
        request,
        range: Some(PosRange::new(start, end)),
    };
    (Query::new(term, Some(state), ask, 100), answer)
}

/// A bound on turns catches a walk that stops making progress.
fn finish(f: &mut Fixture) {
    for _ in 0..32 {
        if f.session.line.is_empty() {
            assert_eq!(f.queued(), 0);
            return;
        }
        f.session.query_step_with(&mut Query::step).expect("step");
    }
    panic!("the word never finished");
}

#[test]
fn a_newer_word_request_ends_the_older_walk() {
    let first = TerminalId::from(1);
    for second in [first, TerminalId::from(2)] {
        let mut f = fixture();
        let (q, full) = word(first, 1);
        f.hand_over(q);
        f.session
            .query_step_with(&mut Query::step)
            .expect("first step");
        assert_eq!(f.queued(), 1);
        let (q, next) = word(second, 2);
        f.hand_over(q);
        if first == second {
            assert_eq!(f.queued(), 1, "the older walk ended without another step");
            assert_eq!(
                f.read(),
                ServerMsg::Span {
                    term: first.into(),
                    request: 1,
                    range: None
                }
            );
        } else {
            assert_eq!(f.queued(), 2);
        }
        finish(&mut f);
        if first != second {
            assert_eq!(f.read(), full);
        }
        assert_eq!(f.read(), next);
    }
}

#[test]
fn a_word_walk_keeps_its_place_before_a_sync() {
    let mut f = fixture();
    let (q, answer) = word(TerminalId::from(1), 1);
    f.hand_over(q);
    f.hand_over_sync(7);
    f.session
        .query_step_with(&mut Query::step)
        .expect("first step");
    assert_eq!(f.queued(), 2, "neither the span nor the sync is done");
    finish(&mut f);
    assert_eq!(f.read(), answer);
    assert_eq!(f.read(), ServerMsg::Synced { id: 7 });
}
