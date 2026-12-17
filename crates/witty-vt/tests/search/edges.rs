//! Searches that start from an edge of the text or from past a row's last cell.

use witty_vt::{
    Direction, Point, Position, QueryError, ScreenKind, Search, SearchFrom, SearchStep, Terminal,
};

use super::common::{fed, feed, terminal_with_scrollback};
use super::support::{self, at, p};
use super::{Bk, F, Span, search};

use ScreenKind::{Alternate, Primary};
use SearchFrom::{At, Edge};

/// The first match of a case-sensitive literal `pattern` from `from`, searched 64 rows at a time.
fn find_edge(t: &Terminal, pattern: &str, from: SearchFrom, direction: Direction) -> Option<Span> {
    support::find_from(t, &search(pattern), from, direction)
}

/// A position on `row` past its last cell.
fn past_the_row(t: &Terminal, row: i64) -> Position {
    Position::new(Primary, p(t, row, 0).line(), u32::MAX)
}

#[test]
fn a_backward_search_from_past_a_rows_last_cell_finds_a_match_in_it() {
    let t = fed(10, 2, 0, "abcdefghix");
    let past = At(past_the_row(&t, 0));
    assert_eq!(find_edge(&t, "x", past, Bk), Some(((0, 9), (0, 9))));
    assert_eq!(
        find_edge(&t, "x", At(p(&t, 0, 9)), Bk),
        None,
        "from itself stays excluded"
    );
    let t = fed(10, 2, 0, "abcdefgh中");
    let past = At(past_the_row(&t, 0));
    assert_eq!(find_edge(&t, "中", past, Bk), Some(((0, 8), (0, 9))));
}

#[test]
fn a_forward_search_from_past_a_rows_last_cell_finds_the_next_lines_match() {
    // The wide character fills the row's last two columns: from past it, a forward search starts on the next line.
    let t = fed(10, 2, 0, "abcdefgh中\r\n中");
    let past = At(past_the_row(&t, 0));
    assert_eq!(find_edge(&t, "中", past, F), Some(((1, 0), (1, 1))));
}

#[test]
fn a_forward_search_from_the_edge_finds_the_oldest_cell() {
    // Six lines through two rows and a history of three: "q" was dropped, "xa" is the oldest held row.
    let t = fed(5, 2, 3, "q\r\nxa\r\nb\r\nxc\r\nd\r\ne");
    assert_eq!(t.position_at(Point { row: -4, col: 0 }), None);
    assert_eq!(
        find_edge(&t, "x", Edge(Primary), F),
        Some(((-3, 0), (-3, 0)))
    );
    let oldest = At(p(&t, -3, 0));
    assert_eq!(find_edge(&t, "x", oldest, F), Some(((-1, 0), (-1, 0))));
}

#[test]
fn a_backward_search_from_the_edge_finds_the_newest_cell() {
    let t = fed(5, 2, 0, "ab\r\ncdefx");
    assert_eq!(
        find_edge(&t, "x", Edge(Primary), Bk),
        Some(((1, 4), (1, 4)))
    );
    let t = fed(5, 2, 0, "ab\r\nabc中");
    assert_eq!(
        find_edge(&t, "中", Edge(Primary), Bk),
        Some(((1, 3), (1, 4)))
    );
}

#[test]
fn narrow_screens_find_the_oldest_cell_from_the_edge() {
    for (cols, input, pattern, found) in [
        (1, "q\r\nx\r\na\r\nb\r\nc\r\nd", "x", ((-3, 0), (-3, 0))),
        (2, "q\r\nxy\r\na\r\nb\r\nc\r\nd", "x", ((-3, 0), (-3, 0))),
        (2, "q\r\n中\r\na\r\nb\r\nc\r\nd", "中", ((-3, 0), (-3, 1))),
    ] {
        let t = fed(cols, 2, 3, input);
        assert_eq!(
            t.position_at(Point { row: -4, col: 0 }),
            None,
            "{cols} {input:?}"
        );
        let edge = find_edge(&t, pattern, Edge(Primary), F);
        assert_eq!(edge, Some(found), "{cols} {input:?}");
    }
}

/// Every step of a search from `from` with a budget of 1, until it ends.
#[expect(clippy::unwrap_used, reason = "a step that errs fails the test")]
fn steps(t: &Terminal, s: &Search, from: SearchFrom, direction: Direction) -> Vec<SearchStep> {
    let mut from = from;
    let mut steps = Vec::new();
    loop {
        let step = t.search(s, from, direction, 1).unwrap();
        steps.push(step);
        match step {
            SearchStep::More(next) => from = At(next),
            SearchStep::Found(_) | SearchStep::NotFound => return steps,
        }
    }
}

#[test]
fn a_search_from_the_edge_resumes_without_repeating_or_skipping_a_line() {
    let s = search("needle");
    let t = fed(10, 5, 0, "needle\r\nbbb\r\naaa");
    let SearchStep::Found(r) = t.search(&s, Edge(Primary), F, 1).unwrap() else {
        panic!("the first line is searched on the first call");
    };
    assert_eq!(support::range(&t, r), ((0, 0), (0, 5)));
    assert_eq!(
        steps(&t, &s, At(r.start), F).last(),
        Some(&SearchStep::NotFound)
    );

    let t = fed(10, 5, 0, "aaa\r\nneedle\r\nbbb");
    let SearchStep::More(q) = t.search(&s, Edge(Primary), F, 1).unwrap() else {
        panic!("the first line spends the budget");
    };
    assert_eq!(at(&t, q), (0, 9));
    let SearchStep::Found(r) = t.search(&s, At(q), F, 1).unwrap() else {
        panic!("the second line is searched from the first one's end");
    };
    assert_eq!(support::range(&t, r), ((1, 0), (1, 5)));
    let SearchStep::More(q) = t.search(&s, Edge(Primary), Bk, 1).unwrap() else {
        panic!("the last line spends the budget");
    };
    assert_eq!(at(&t, q), (4, 0));

    // Five lines, three of text and two blank: one step per line, each past the last.
    let t = fed(10, 5, 0, "aaa\r\nbbb\r\nccc");
    let rows: Vec<_> = steps(&t, &s, Edge(Primary), F)
        .into_iter()
        .map(|step| match step {
            SearchStep::More(q) => Some(at(&t, q)),
            SearchStep::NotFound => None,
            SearchStep::Found(r) => panic!("nothing matches, yet found {r:?}"),
        })
        .collect();
    let expected = [Some((0, 9)), Some((1, 9)), Some((2, 9)), Some((3, 9)), None];
    assert_eq!(rows, expected);
}

#[test]
fn an_edge_on_the_inactive_screen_is_an_error() {
    let mut t = terminal_with_scrollback(10, 2, 2);
    feed(&mut t, b"first\r\nx");
    feed(&mut t, b"\x1b[?1049h");
    assert_eq!(
        t.search(&search("x"), Edge(Primary), F, 64),
        Err(QueryError::OtherScreen)
    );
    assert_eq!(
        t.search(&search("x"), Edge(Alternate), F, 64),
        Ok(SearchStep::NotFound)
    );
}
