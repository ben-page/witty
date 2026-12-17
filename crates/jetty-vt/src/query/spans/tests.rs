use super::*;
use crate::grid::testing::grid;

fn word(lines: Lines<'_>, at: Point, chars: &str, budget: usize) -> (Point, Point, bool) {
    let (start, end, open) = super::word(lines, at, chars, budget);
    (start, end, open.is_some())
}

fn pt(row: i64, col: u16) -> Point {
    Point { row, col }
}

#[test]
fn classes() {
    assert_eq!(class(' ', ""), Class::Blank);
    for c in ['a', '9', 'é', '世'] {
        assert_eq!(class(c, ""), Class::Word, "{c}");
    }
    assert_eq!(class('_', ""), Class::Other('_'));
    assert_eq!(class('_', "_-"), Class::Word);
    assert_eq!(class('(', ""), Class::Other('('));
}

#[test]
fn a_word_span_stops_at_its_bound() {
    // One token over eight rows: six in history (-6 to -1), two live.
    let mut text = vec!["abcd+"; 7];
    text.push("ab");
    let g = grid(4, 2, 100, &text);
    let lines = Lines::new(&g);
    let word = |budget| word(lines, pt(-3, 2), "", budget);
    assert_eq!(word(3), (pt(-4, 0), pt(-2, 3), true), "one row each side");
    assert_eq!(
        word(2),
        (pt(-3, 0), pt(-2, 3), true),
        "the extra row goes below"
    );
    assert_eq!(word(0), (pt(-3, 0), pt(-3, 3), true), "0 behaves as 1");
    assert_eq!(word(7), (pt(-6, 0), pt(0, 3), true), "one row short below");
    assert_eq!(
        word(8),
        (pt(-6, 0), pt(1, 1), false),
        "the word ends at its bound"
    );
    assert_eq!(word(usize::MAX), (pt(-6, 0), pt(1, 1), false));
}

#[test]
fn a_bounded_word_span_does_not_stop_at_a_class_change() {
    // The bound ends on a row whose word ends with it: the next row goes on, but with a blank.
    let g = grid(4, 3, 100, &["abcd+", "efgh+", " xyz"]);
    let lines = Lines::new(&g);
    assert_eq!(word(lines, pt(0, 1), "", 2), (pt(0, 0), pt(1, 3), false));
}

#[test]
fn a_word_span_bound_inside_a_wide_character_keeps_it_whole() {
    // `abc` and a leading spacer, then `中de`, `fg中`, `hi`: one token; row -1 is in history.
    let g = grid(4, 3, 100, &["abc>+", "中de+", "fg中+", "hi"]);
    let lines = Lines::new(&g);
    let word = |at, budget| word(lines, at, "", budget);
    // On the spacer half: the walk centres on the wide character's row and starts at its first half.
    assert_eq!(word(pt(0, 1), 1), (pt(0, 0), pt(0, 3), true));
    // A wide character in a row's last two columns ends the span at its second half.
    assert_eq!(word(pt(1, 0), 1), (pt(1, 0), pt(1, 3), true));
    // The leading spacer before the bound is not text: the span ends before it.
    assert_eq!(word(pt(-1, 0), 1), (pt(-1, 0), pt(-1, 2), true));
    assert_eq!(word(pt(0, 1), 100), (pt(-1, 0), pt(2, 1), false));
}
