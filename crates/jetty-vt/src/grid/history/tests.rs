//! Tests for the scrollback ring.

use super::super::MarkKinds;
use super::super::{Color, ColumnResize, GridCursor, Point, Style, Styles};
use super::*;
use crate::grid::testing::{check_invariants, grid, history_text, row, screen_text};

fn at(line: u64, offset: u32) -> LineOffset {
    LineOffset { line, offset }
}

fn texts(history: &History) -> Vec<String> {
    history.iter().map(Row::text).collect()
}

fn history(cap: usize, rows: &[&str]) -> History {
    let mut history = History::new(cap);
    for text in rows {
        history.push(row(5, text));
    }
    history
}

#[test]
fn push_below_the_cap_keeps_every_row() {
    let mut history = History::new(3);
    assert!(history.push(row(5, "a")).is_none());
    assert!(history.push(row(5, "b")).is_none());
    assert_eq!(history.len(), 2);
    assert_eq!(history.get(0).map(Row::text).as_deref(), Some("a"));
    assert_eq!(texts(&history), ["a", "b"]);
}

#[test]
fn push_at_the_cap_returns_the_oldest_for_reuse() {
    let mut history = History::new(2);
    history.push(row(5, "a"));
    history.push(row(5, "b"));
    let evicted = history.push(row(5, "c"));
    assert_eq!(evicted.as_ref().map(Row::text).as_deref(), Some("a"));
    assert_eq!(texts(&history), ["b", "c"]);
}

#[test]
fn cap_zero_returns_the_pushed_row() {
    let mut history = History::new(0);
    let returned = history.push(row(5, "a"));
    assert_eq!(returned.as_ref().map(Row::text).as_deref(), Some("a"));
    assert_eq!(history.len(), 0);
    assert_eq!(history.live_start(), at(1, 0));
}

#[test]
fn capacity_never_exceeds_the_cap() {
    let mut capped = History::new(100);
    for _ in 0..1_000 {
        capped.push(row(5, "x"));
    }
    assert!(capped.rows.capacity() <= 100);
    let mut roomy = History::new(10_000);
    for _ in 0..20 {
        roomy.push(row(5, "x"));
    }
    assert!(
        (20..=32).contains(&roomy.rows.capacity()),
        "{}",
        roomy.rows.capacity()
    );
}

#[test]
fn pushed_rows_are_numbered_from_the_live_line() {
    let history = history(9, &["a", "bcdef+", "gh"]);
    assert_eq!(history.row_start(0), Some(at(0, 0)));
    assert_eq!(history.row_start(1), Some(at(1, 0)));
    assert_eq!(history.row_start(2), Some(at(1, 5)));
    assert_eq!(history.live_start(), at(2, 0));
    assert_eq!(history.row_start(3), None);
}

#[test]
fn a_leading_spacer_is_not_counted() {
    let history = history(9, &["abcd>+", "中"]);
    assert_eq!(history.row_start(1), Some(at(0, 4)));
    assert_eq!(history.get(0).expect("row 0").content_len(), 4);
}

#[test]
fn evicting_a_line_head_keeps_its_offsets() {
    let history = history(2, &["abcde+", "fghij+", "k"]);
    assert_eq!(texts(&history), ["fghij", "k"]);
    assert_eq!(history.row_start(0), Some(at(0, 5)));
    assert_eq!(history.row_start(1), Some(at(0, 10)));
}

#[test]
fn evicting_whole_lines_moves_the_oldest_line() {
    let history = history(1, &["a", "b", "c"]);
    assert_eq!(history.row_start(0), Some(at(2, 0)));
}

#[test]
fn pop_newest_returns_rows_to_the_live_screen() {
    let mut history = history(9, &["a", "bcdef+", "gh"]);
    let mut popped = Vec::new();
    while let Some(row) = history.pop_newest() {
        popped.push((row.text(), history.live_start()));
    }
    let expected = [("gh", at(1, 5)), ("bcdef", at(1, 0)), ("a", at(0, 0))];
    assert_eq!(popped.len(), expected.len());
    for ((text, live), (want_text, want_live)) in popped.iter().zip(expected) {
        assert_eq!((text.as_str(), *live), (want_text, want_live));
    }
    assert!(history.pop_newest().is_none());
}

#[test]
fn clear_gives_the_rings_memory_back() {
    let mut history = history(100, &["a", "b", "c"]);
    assert!(history.rows.capacity() >= 3);
    history.clear();
    assert_eq!(history.rows.capacity(), 0);
}

#[test]
fn clear_gives_the_line_indexs_memory_back() {
    // ED 3 and RIS: a user clearing scrollback expects its memory back, the line index's as well as the ring's.
    let mut history = history(100, &["a", "b", "c"]);
    assert!(history.lines.slots() >= 3);
    history.clear();
    assert_eq!(history.lines.slots(), 0);
    assert_eq!(history.header_bytes(), 0);
}

#[test]
fn clear_forgets_rows_but_not_numbers() {
    let mut history = history(9, &["a", "b", "c"]);
    history.clear();
    assert_eq!(history.len(), 0);
    assert_eq!(history.live_start(), at(3, 0));
    history.push(row(5, "d"));
    assert_eq!(history.row_start(0), Some(at(3, 0)));
}

#[test]
fn find_names_the_row_holding_an_offset() {
    let mut history = history(3, &["abcde+", "fgh", "x"]);
    assert_eq!(history.find(at(0, 7)), HistoryHit::Row(1));
    assert_eq!(history.find(at(0, 99)), HistoryHit::Row(1));
    assert_eq!(history.find(at(1, 0)), HistoryHit::Row(2));
    assert_eq!(history.find(at(2, 0)), HistoryHit::Later);
    history.push(row(5, "y"));
    assert_eq!(history.find(at(0, 2)), HistoryHit::Gone);
    assert_eq!(history.find(at(0, 7)), HistoryHit::Row(0));
}

#[test]
fn rebuild_keeps_the_newest_four_caps_of_rows() {
    let mut history = History::new(1);
    let rows = vec![
        row(2, "ab+"),
        row(2, "cd+"),
        row(2, "ef+"),
        row(2, "gh+"),
        row(2, "i"),
    ];
    let starts = [at(4, 0), at(4, 2), at(4, 4), at(4, 6), at(4, 8)];
    history.rebuild(rows, &starts, at(5, 0));
    assert_eq!(texts(&history), ["cd", "ef", "gh", "i"]);
    assert_eq!(history.row_start(0), Some(at(4, 2)));
    assert_eq!(history.row_start(3), Some(at(4, 8)));
    assert_eq!(history.live_start(), at(5, 0));
}

#[test]
fn push_screen_pushes_rows_up_to_the_last_non_blank() {
    let mut grid = grid(5, 4, 10, &["a", "", "b", ""]);
    grid.push_screen(Cell::BLANK);
    assert_eq!(history_text(&grid), ["a", "", "b"]);
    assert_eq!(screen_text(&grid), ["", "", "", ""]);
    assert_eq!(grid.history().live_start(), at(3, 0));
}

#[test]
fn push_screen_keeps_a_marked_row_below_the_text() {
    let mut grid = grid(5, 3, 10, &["a"]);
    grid.rows[2].set_marks(MarkKinds::PROMPT);
    grid.push_screen(Cell::BLANK);
    assert_eq!(history_text(&grid), ["a", "", ""]);
    assert_eq!(
        grid.history().get(2).map(Row::marks),
        Some(MarkKinds::PROMPT)
    );
}

#[test]
fn push_screen_of_a_blank_screen_pushes_nothing() {
    let mut grid = grid(5, 2, 10, &[]);
    grid.push_screen(Cell::BLANK);
    assert!(grid.history().is_empty());
    assert_eq!(grid.history().live_start(), at(0, 0));
}

#[test]
fn push_screen_keeps_a_wrapped_line_whole() {
    let mut grid = grid(5, 3, 10, &["abcde+", "fg", ""]);
    grid.push_screen(Cell::BLANK);
    assert_eq!(history_text(&grid), ["abcde", "fg"]);
    assert!(grid.history().get(0).is_some_and(Row::wraps));
    assert_eq!(grid.history().row_start(1), Some(at(0, 5)));
}

#[test]
fn push_screen_fills_with_the_blank_cell() {
    let mut styles = Styles::new();
    let blue = styles.intern(&Style {
        bg: Color::Indexed(4),
        ..Style::default()
    });
    let blank = Cell::new(' ', blue);
    let mut grid = grid(5, 3, 10, &["a", "b"]);
    grid.push_screen(blank);
    assert!(
        grid.rows()
            .iter()
            .all(|row| row.cells().iter().all(|cell| *cell == blank))
    );
}

fn blank_row() -> Row {
    Row::new(5, Cell::BLANK)
}

#[test]
fn is_blank_accepts_a_default_row() {
    assert!(blank_row().is_blank());
}

#[test]
fn is_blank_rejects_text() {
    assert!(!row(5, "a").is_blank());
}

#[test]
fn is_blank_rejects_a_styled_cell() {
    let mut styles = Styles::new();
    let blue = styles.intern(&Style {
        bg: Color::Indexed(4),
        ..Style::default()
    });
    let mut tinted = blank_row();
    tinted.put(2, Cell::new(' ', blue));
    assert!(!tinted.is_blank());
}

#[test]
fn is_blank_rejects_a_zero_width_mark() {
    let mut marked = blank_row();
    assert!(marked.push_zero_width(1, '\u{301}'));
    assert!(!marked.is_blank());
}

#[test]
fn is_blank_rejects_shell_marks() {
    let mut marked = blank_row();
    marked.set_marks(MarkKinds::PROMPT);
    assert!(!marked.is_blank());
}

#[test]
fn is_blank_rejects_an_exit_status() {
    let mut status = blank_row();
    status.set_exit_status(Some(0));
    assert!(!status.is_blank());
}

#[test]
fn is_blank_rejects_a_wrapping_row() {
    let mut wrapping = blank_row();
    wrapping.set_wraps(true);
    assert!(!wrapping.is_blank());
}

#[test]
#[cfg_attr(debug_assertions, should_panic(expected = "needs an empty history"))]
fn start_live_at_rejects_a_history_that_holds_rows() {
    let mut grid = grid(5, 2, 10, &["a", "b", "c"]);
    assert_eq!(grid.history.len(), 1);
    let next = grid.history.live_start().line + 1;
    grid.history.start_live_at(at(next, 0));
}

/// A grid of 10 columns whose history holds one logical line of `rows` rows under a cap of `cap` rows, built as
/// `locate_deep_in_a_long_line` builds its line. Every row's text names the row: row 7 reads `0000000007`.
fn long_line(rows: usize, cap: usize) -> Grid {
    let mut grid = grid(10, 2, cap, &[]);
    for i in 0..rows {
        let mut held = row(10, &format!("{i:010}"));
        held.set_wraps(i + 1 != rows);
        grid.history.push(held);
    }
    grid
}

fn pt(row: i64, col: u16) -> Point {
    Point { row, col }
}

/// The text of the row holding `point` and the character at it: which cell `point` names.
fn cell_at(grid: &Grid, point: Point) -> Option<(String, char)> {
    let row = if point.row < 0 {
        let back = usize::try_from(point.row.unsigned_abs()).ok()?;
        grid.history()
            .get(grid.history().len().checked_sub(back)?)?
    } else {
        grid.rows().get(usize::try_from(point.row).ok()?)?
    };
    let cell = row.cells().get(usize::from(point.col))?;
    Some((row.text(), cell.ch()))
}

/// Asserts that every held row starts where the summing oracle says.
fn assert_starts_match_the_oracle(history: &History) {
    for index in 0..history.len() {
        assert_eq!(
            history.row_start(index),
            history.summed_row_start(index),
            "row {index}"
        );
    }
}

#[test]
fn offsets_survive_evicting_part_of_a_line() {
    // Review Focus 2: a selection's ends, a search match and the scroll anchor inside one long line name the same
    // cells after the line's oldest rows are evicted, and the rows that remain keep their starts.
    let mut grid = long_line(5_000, 5_000);
    let named = [pt(-3_400, 3), pt(-2_500, 0), pt(-433, 8), pt(-1, 9)];
    let before: Vec<_> = named
        .iter()
        .map(|&point| {
            let at = grid
                .position_at(point)
                .expect("a held point has a position");
            (at, cell_at(&grid, point).expect("a held cell"))
        })
        .collect();
    let oldest = grid.position_at(pt(-5_000, 4)).expect("the oldest row");
    let starts: Vec<_> = (0..5_000)
        .map(|i| grid.history().row_start(i).expect("a held row"))
        .collect();

    for i in 0..1_500 {
        grid.history.push(row(10, &format!("after {i}")));
    }

    assert_eq!(grid.history().len(), 5_000);
    for (i, start) in starts.iter().enumerate().skip(1_500) {
        assert_eq!(grid.history().row_start(i - 1_500), Some(*start), "row {i}");
    }
    assert_eq!(grid.locate(oldest), None, "evicted text has no location");
    assert_eq!(grid.history().find(starts[1_500]), HistoryHit::Row(0));
    for (at, cell) in before {
        let point = grid
            .locate(at)
            .unwrap_or_else(|| panic!("{at:?} was not evicted: it is located"));
        assert_eq!(cell_at(&grid, point), Some(cell), "{at:?}");
        assert_eq!(grid.position_at(point), Some(at));
    }
    assert_starts_match_the_oracle(grid.history());
    check_invariants(&grid);
}

#[test]
fn a_line_whose_first_rows_were_evicted_finds_its_remaining_rows() {
    let history = history(3, &["abcde+", "fghij+", "klmno+", "pq"]);
    assert_eq!(texts(&history), ["fghij", "klmno", "pq"]);
    assert_eq!(history.row_start(0), Some(at(0, 5)));
    assert_eq!(history.find(at(0, 0)), HistoryHit::Gone);
    assert_eq!(history.find(at(0, 4)), HistoryHit::Gone);
    assert_eq!(history.find(at(0, 5)), HistoryHit::Row(0));
    assert_eq!(history.find(at(0, 9)), HistoryHit::Row(0));
    assert_eq!(history.find(at(0, 10)), HistoryHit::Row(1));
    assert_eq!(history.find(at(0, 15)), HistoryHit::Row(2));
    assert_eq!(history.find(at(0, 99)), HistoryHit::Row(2));
    assert_eq!(history.find(at(1, 0)), HistoryHit::Later);
    assert_starts_match_the_oracle(&history);
}

#[test]
fn a_line_of_one_row_is_found_at_every_offset() {
    let history = history(9, &["abcde+", "fg", "h", "ijklm+", "n"]);
    assert_eq!(history.row_start(2), Some(at(1, 0)));
    assert_eq!(history.find(at(1, 0)), HistoryHit::Row(2));
    assert_eq!(history.find(at(1, 4)), HistoryHit::Row(2));
    assert_eq!(history.find(at(1, 99)), HistoryHit::Row(2));
    assert_eq!(history.find(at(0, 5)), HistoryHit::Row(1));
    assert_eq!(history.find(at(2, 5)), HistoryHit::Row(4));
    let mut one = History::new(1);
    one.push(row(5, "abc"));
    one.push(row(5, "d"));
    assert_eq!(one.row_start(0), Some(at(1, 0)));
    assert_eq!(one.find(at(0, 0)), HistoryHit::Gone);
    assert_eq!(one.find(at(1, 3)), HistoryHit::Row(0));
    assert_starts_match_the_oracle(&history);
    assert_starts_match_the_oracle(&one);
}

#[test]
fn an_empty_history_holds_no_row() {
    let fresh = History::new(5);
    assert_eq!(fresh.row_start(0), None);
    assert_eq!(fresh.find(at(0, 0)), HistoryHit::Later);
    let mut none = History::new(0);
    none.push(row(5, "a"));
    assert_eq!(none.row_start(0), None);
    assert_eq!(none.find(at(0, 0)), HistoryHit::Gone);
    assert_eq!(none.find(at(1, 0)), HistoryHit::Later);
    let mut emptied = history(5, &["abcde+", "f"]);
    while emptied.pop_newest().is_some() {}
    assert_eq!(emptied.row_start(0), None);
    assert_eq!(emptied.find(at(0, 0)), HistoryHit::Later);
    emptied.push(row(5, "g"));
    assert_eq!(emptied.row_start(0), Some(at(0, 0)));
    assert_starts_match_the_oracle(&emptied);
}

#[test]
fn a_reflow_between_two_lookups_keeps_every_position_on_its_character() {
    let text: Vec<String> = (0..40)
        .map(|i| {
            let letters: String = (0..10).map(|c| char::from(b'a' + (i + c) % 26)).collect();
            if i == 39 { letters } else { letters + "+" }
        })
        .collect();
    let lines: Vec<&str> = text.iter().map(String::as_str).collect();
    let mut grid = grid(10, 3, 100, &lines);
    let named = [pt(-37, 2), pt(-20, 9), pt(-1, 5), pt(1, 4)];
    let before: Vec<_> = named
        .iter()
        .map(|&point| {
            let at = grid.position_at(point).expect("a point on the grid");
            (at, cell_at(&grid, point).expect("a cell").1)
        })
        .collect();
    let mut cursor = GridCursor {
        row: 2,
        col: 0,
        pending_wrap: false,
    };
    for cols in [7, 10] {
        cursor = grid.resize_cols(cols, ColumnResize::Reflow, cursor, &mut Styles::new());
        assert_starts_match_the_oracle(grid.history());
        check_invariants(&grid);
        for &(at, ch) in &before {
            let point = grid.locate(at).expect("reflow keeps the text");
            assert_eq!(
                cell_at(&grid, point).map(|cell| cell.1),
                Some(ch),
                "{at:?} at {cols} columns"
            );
            assert_eq!(
                grid.position_at(point),
                Some(at),
                "{at:?} at {cols} columns"
            );
        }
    }
}

#[test]
fn a_clear_between_two_lookups_forgets_the_rows_and_keeps_numbering() {
    let mut history = history(9, &["abcde+", "fghij+", "kl", "m"]);
    assert_eq!(history.find(at(0, 7)), HistoryHit::Row(1));
    history.clear();
    assert_eq!(history.row_start(0), None);
    assert_eq!(history.find(at(0, 7)), HistoryHit::Gone);
    assert_eq!(history.find(at(1, 0)), HistoryHit::Gone);
    assert_eq!(history.find(at(2, 0)), HistoryHit::Later);
    history.push(row(5, "nopqr+"));
    history.push(row(5, "s"));
    assert_eq!(history.row_start(1), Some(at(2, 5)));
    assert_eq!(history.find(at(2, 6)), HistoryHit::Row(1));
    assert_eq!(history.find(at(0, 7)), HistoryHit::Gone);
    assert_starts_match_the_oracle(&history);
}

#[test]
fn a_held_rows_start_costs_no_bytes() {
    // The start fills padding that `Row`'s other fields leave; `History::HEADER_BYTES_PER_ROW` counts a held row.
    assert_eq!(size_of::<Row>(), 40);
}
