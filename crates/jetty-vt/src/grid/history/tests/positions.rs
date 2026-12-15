//! Positions in a long line: lookups across eviction, reflow and clear.

use super::*;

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
    // A selection's ends, a search match and the scroll anchor inside one long line name the same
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
        cursor = grid
            .resize_cols(
                Size::new(cols, 3),
                ColumnResize::Reflow,
                cursor,
                None,
                &mut Styles::new(),
            )
            .cursor;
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
