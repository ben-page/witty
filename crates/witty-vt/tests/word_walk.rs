//! A double-click can take many steps while the terminal keeps changing.
#![allow(clippy::unwrap_used)]

use witty_vt::{QueryError, Size, SpanKind, SpanStep, Terminal, TextRange, TextShape};

#[path = "support/common.rs"]
mod common;
#[path = "support/query.rs"]
mod support;

use common::{fed, feed};
use support::{p, text_all};

fn start(t: &Terminal, row: i64, budget: usize) -> SpanStep {
    t.span(p(t, row, 1), SpanKind::Word, "", budget).unwrap()
}

fn finish(t: &Terminal, mut step: SpanStep, budget: usize) -> (TextRange, usize) {
    for count in 1..=100 {
        match step {
            SpanStep::Done(range) => return (range, count),
            SpanStep::More(walk) => step = t.walk_word(&walk, "", budget).unwrap(),
        }
    }
    panic!("the word did not end")
}

#[test]
fn a_walk_gives_what_an_unbounded_span_gives() {
    // Each pair of wide glyphs leaves a leading spacer before the next pair.
    for input in ["中世\u{301}".repeat(40), " ".repeat(200)] {
        let t = fed(5, 20, 20, input);
        let SpanStep::Done(expected) = start(&t, 0, usize::MAX) else {
            panic!("unbounded");
        };
        assert_eq!(expected.start, p(&t, -20, 0));
        for row in -20..20 {
            for budget in [1, 2, 3, 7, 40, 41] {
                let (range, count) = finish(&t, start(&t, row, budget), budget);
                assert_eq!(range, expected, "row {row}, budget {budget}");
                let min = 40_usize.div_ceil(budget);
                assert!(
                    (min..=min + 2).contains(&count),
                    "{count} steps at row {row}, budget {budget}"
                );
            }
        }
    }
    let t = fed(5, 1, 0, "a(b");
    let at = p(&t, 0, 1);
    assert_eq!(
        start(&t, 0, 1),
        SpanStep::Done(TextRange { start: at, end: at })
    );
}

#[test]
fn the_text_may_move_between_steps() {
    let word = "a".repeat(50);
    let terminal = || fed(5, 5, 5, &word);
    let mut t = terminal();
    let step = start(&t, 0, 3);
    let SpanStep::More(ref walk) = step else {
        panic!("a long word")
    };
    let end = p(&t, 4, 4);
    feed(&mut t, b"\r\n".repeat(5).as_slice());
    assert_eq!(
        finish(&t, step.clone(), 3).0,
        TextRange {
            start: p(&t, -5, 0),
            end
        }
    );
    feed(&mut t, b"\r\n".repeat(5).as_slice());
    assert_eq!(t.walk_word(walk, "", 3), Err(QueryError::Stale));

    let mut t = terminal();
    feed(&mut t, b"\x1b[3J");
    assert_eq!(
        finish(&t, step.clone(), 3).0,
        TextRange {
            start: p(&t, 0, 0),
            end
        }
    );

    let mut t = terminal();
    feed(&mut t, b"\x1b[?1049h");
    assert_eq!(t.walk_word(walk, "", 3), Err(QueryError::OtherScreen));
    feed(&mut t, b"\x1b[?1049l");
    assert_eq!(
        finish(&t, step, 3).0,
        TextRange {
            start: p(&t, -5, 0),
            end
        }
    );

    let mut t = fed(5, 5, 30, &word);
    let step = start(&t, 0, 3);
    t.resize(Size::new(9, 5));
    let SpanStep::More(walk) = step else {
        panic!("a long word")
    };
    let step = t.walk_word(&walk, "", 1).unwrap();
    t.resize(Size::new(3, 5));
    let range = finish(&t, step, 3).0;
    assert_eq!(
        text_all(&t, range.start, range.end, TextShape::Stream).unwrap(),
        word
    );

    changed_cuts();
}

fn changed_cuts() {
    let terminal = || fed(5, 5, 5, "a".repeat(50));
    for replacement in [" ", "("] {
        let mut t = terminal();
        let SpanStep::More(walk) = start(&t, 2, 1) else {
            panic!("a long word")
        };
        // A changed newer cut closes even while the older side spends the entire budget.
        feed(
            &mut t,
            format!("\x1b[3;5H{}", replacement.repeat(2)).as_bytes(),
        );
        let step = t.walk_word(&walk, "", 1).unwrap();
        feed(&mut t, b"\x1b[3;5Haa");
        assert_eq!(
            finish(&t, step, 1).0,
            TextRange {
                start: p(&t, -5, 0),
                end: p(&t, 2, 4)
            }
        );

        let end = p(&t, 4, 4);
        let mut t = terminal();
        let step = start(&t, 2, 1);
        // Replace the first cell of the cut and its neighbours on the older side.
        feed(
            &mut t,
            format!("\x1b[2;4H{}", replacement.repeat(3)).as_bytes(),
        );
        assert_eq!(
            finish(&t, step, 1).0,
            TextRange {
                start: p(&t, 2, 0),
                end
            }
        );
    }
}

#[test]
fn a_word_that_grows_as_it_is_read_ends() {
    const ROWS: usize = 40;
    const BUDGET: usize = 4;
    for (history, rate) in [(500, 8), (20, 2), (20, 8)] {
        let mut t = fed(5, 20, history, "x".repeat(ROWS * 5));
        let mut step = start(&t, 0, BUDGET);
        let original_end = p(&t, 19, 4);
        let mut count = 1;
        while let SpanStep::More(ref walk) = step {
            count += 1;
            assert!(count <= 2 * ROWS / BUDGET + 3);
            feed(&mut t, &vec![b'x'; rate * 5]);
            match t.walk_word(walk, "", BUDGET) {
                Err(QueryError::Stale) if history == 20 && rate == 8 => break,
                result => step = result.unwrap(),
            }
        }
        if let SpanStep::Done(range) = step {
            let top = -i64::try_from(t.grid().history().len()).unwrap();
            assert_eq!(range.start, p(&t, top, 0));
            assert!(range.end >= original_end);
        }
    }
}
