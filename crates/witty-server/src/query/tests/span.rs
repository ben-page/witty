use super::*;

fn long_word() -> (TermState, Query) {
    let mut state = TermState::new(5, 5, 1995);
    state.feed(&[b'a'; 10000], Instant::now(), &mut EventBatch::new());
    let q = query(Ask::Span {
        request: 1,
        at: state.position_at_line(-995, 0).expect("held"),
        kind: SpanKind::Word,
        word_chars: String::new(),
    });
    (state, q)
}

#[test]
fn a_word_longer_than_a_step_is_answered_whole() {
    let (state, mut q) = long_word();
    let (answer, steps) = run(&mut q, &state);
    let end = state.position_at_line(4, 4).expect("held");
    assert_eq!(
        answer,
        Answer::Span(Some(PosRange::new(state.oldest(), end)))
    );
    assert!(steps > 1);
}

#[test]
fn a_word_evicted_between_steps_answers_what_is_held() {
    for rows in [1000, 2000] {
        let (mut state, mut q) = long_word();
        let end = state.position_at_line(4, 4).expect("held");
        assert_eq!(q.prepare(), None);
        assert_eq!(q.step(&Guard::take(&state, &Cell::new(0))), None);
        state.feed(
            &b"\r\n".repeat(rows),
            Instant::now(),
            &mut EventBatch::new(),
        );
        let expected = (rows == 1000).then(|| PosRange::new(state.oldest(), end));
        assert_eq!(run(&mut q, &state).0, Answer::Span(expected));
    }
}

#[test]
fn a_long_command_yields_and_fails_closed_on_eviction() {
    let mut state = TermState::new(20, 5, 2000);
    let mut input = b"\x1b]133;A\x07$ make\r\n\x1b]133;C\x07".to_vec();
    input.extend(b"out\r\n".repeat(1200));
    state.feed(&input, Instant::now(), &mut EventBatch::new());
    let command = || {
        query(Ask::Span {
            request: 5,
            at: state.oldest(),
            kind: SpanKind::CommandOutput,
            word_chars: String::new(),
        })
    };
    let (answer, steps) = run(&mut command(), &state);
    assert!(matches!(answer, Answer::Span(Some(_))));
    assert!(steps > 2);
    let mut q = command();
    assert_eq!(q.prepare(), None);
    assert_eq!(q.step(&Guard::take(&state, &Cell::new(0))), None);
    state.feed(
        &b"\r\n".repeat(2100),
        Instant::now(),
        &mut EventBatch::new(),
    );
    assert_eq!(run(&mut q, &state).0, Answer::Span(None));
}
