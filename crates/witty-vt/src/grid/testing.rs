//! Builders, readers and an invariant checker for grid tests.

use std::sync::Arc;

use crate::config::Size;
use crate::grid::numbers::{GAP, UNNUMBERED};
use crate::grid::{
    Cell, CellKind, ColumnResize, CommandRow, Grid, GridCursor, History, LineOffset, MarkKinds,
    Point, Row, StyleId, Styles,
};

/// Builds one row of `cols` cells from `text`: `中` is a wide cell and its spacer, a final `>` writes a leading
/// spacer in the last column, a combining mark attaches to the cell before it, and a trailing `+` makes the row wrap.
pub(crate) fn row(cols: u16, text: &str) -> Row {
    let (text, wraps) = text.strip_suffix('+').map_or((text, false), |t| (t, true));
    let (text, leading_spacer) = text.strip_suffix('>').map_or((text, false), |t| (t, true));
    let mut row = Row::new(usize::from(cols), Cell::BLANK);
    let mut col = 0;
    let mut last = 0;
    for ch in text.chars() {
        if ch == '\u{301}' {
            assert!(row.push_zero_width(last, ch), "mark at column {last}");
            continue;
        }
        last = col;
        if ch == '中' {
            row.put(
                col,
                Cell::new(ch, StyleId::DEFAULT).with_kind(CellKind::Wide),
            );
            row.put(
                col + 1,
                Cell::new(' ', StyleId::DEFAULT).with_kind(CellKind::Spacer),
            );
            col += 2;
        } else {
            row.put(col, Cell::new(ch, StyleId::DEFAULT));
            col += 1;
        }
    }
    if leading_spacer {
        let at = usize::from(cols) - 1;
        row.put(
            at,
            Cell::new(' ', StyleId::DEFAULT).with_kind(CellKind::LeadingSpacer),
        );
    }
    row.set_wraps(wraps);
    row
}

/// Builds a grid from rows of text, top to bottom, scrolling the whole grid into history when the text is
/// taller than the screen. A wrapping row that scrolls up keeps its flag, continuing on the row written next, as
/// `Screen::wrap_line` leaves it.
pub(crate) fn grid(cols: u16, rows: u16, cap: usize, text: &[&str]) -> Grid {
    let mut grid = Grid::new(Size::new(cols, rows), cap);
    let last = usize::from(rows) - 1;
    for (i, line) in text.iter().enumerate() {
        if i > last {
            if grid.rows[last].wraps() {
                grid.scroll_up_continuing(0..=rows - 1, Cell::BLANK);
            } else {
                grid.scroll_up(0..=rows - 1, 1, Cell::BLANK);
            }
        }
        let at = i.min(last);
        replace_row(&mut grid, at, row(cols, line));
    }
    grid
}

/// Puts `row` in place of live row `at`, on the line that row starts.
pub(crate) fn replace_row(grid: &mut Grid, at: usize, mut row: Row) {
    row.set_start(grid.rows[at].start());
    grid.rows[at] = row;
}

/// The place `offset` cells into the `opened`th line, from 0, that opened at the bottom of a grid. A row that opened
/// for a soft wrap is no line and does not count.
pub(crate) fn at(opened: u64, offset: u32) -> LineOffset {
    LineOffset {
        line: (opened + 1) * GAP,
        offset,
    }
}

/// The history rows' text, oldest first.
pub(crate) fn history_text(grid: &Grid) -> Vec<String> {
    grid.history().iter().map(Row::text).collect()
}

/// The live rows' text, top first.
pub(crate) fn screen_text(grid: &Grid) -> Vec<String> {
    grid.rows().iter().map(Row::text).collect()
}

/// The live rows that wrap.
pub(crate) fn wrapped(grid: &Grid) -> Vec<u16> {
    (0..grid.size().rows())
        .filter(|&r| grid.rows()[usize::from(r)].wraps())
        .collect()
}

/// Panics naming the first broken storage invariant.
pub(crate) fn check_invariants(grid: &Grid) {
    check_invariants_of(grid, "grid");
}

/// [`check_invariants`] for a grid called `name`: a failure names it, and its rows as "history row 3" or "live row 3".
pub(crate) fn check_invariants_of(grid: &Grid, name: &str) {
    let history = grid.history();
    assert!(
        history.len() <= history.cap().saturating_mul(History::REFLOW_CAP_MULTIPLE),
        "{name}: history holds more than a reflow may keep"
    );
    assert_eq!(
        history.row_start(history.len()),
        None,
        "{name}: history keeps a start past its newest row"
    );
    // The start and the row before, to check that starts rise down the text and that a line goes on where it wraps.
    let mut above: Option<(LineOffset, bool)> = None;
    let mut follow = |start: LineOffset, row: &Row, which: &str| {
        assert_ne!(start.line, UNNUMBERED, "{which} has no number");
        match above {
            Some((next, true)) => assert_eq!(
                start, next,
                "{which} does not start where the row before ended"
            ),
            Some((last, false)) => assert!(
                start.line > last.line,
                "{which} starts line {}, which does not follow line {}",
                start.line,
                last.line
            ),
            None => {}
        }
        above = Some(if row.wraps() {
            (start.after(row), true)
        } else {
            (start, false)
        });
    };
    for (i, row) in history.iter().enumerate() {
        check_pairs(row, &format!("{name}: history row {i}"));
        let start = history
            .row_start(i)
            .unwrap_or_else(|| panic!("{name}: held row {i} has no start"));
        assert_eq!(
            Some(start),
            history.summed_row_start(i),
            "{name}: held row {i} does not start where its line's rows before it sum to"
        );
        follow(start, row, &format!("{name}: held row {i}"));
    }
    for (i, row) in grid.rows().iter().enumerate() {
        check_pairs(row, &format!("{name}: live row {i}"));
        follow(grid.start_of(i), row, &format!("{name}: live row {i}"));
    }
}

/// Reflows copies of `grid` to the columns of `to`, the size the resize ends with, with the cursor at `cursor`, by
/// [`Grid::resize_cols`], which moves a line that fits unchanged, and by the full rewrap, which rewrites every row;
/// panics, naming `case`, where the two differ: the grids ([`check_same_grid`]), the cursor, or the place of the saved
/// cursor `saved`. The moving reflow interns its leading spacers' styles in `styles`, as a resize does, and the full
/// rewrap in a copy of it. Returns the grid the moving reflow left and its cursor.
pub(crate) fn check_reflow_against_full_rewrap(
    grid: &Grid,
    styles: &mut Styles,
    to: Size,
    cursor: GridCursor,
    saved: Option<GridCursor>,
    case: &str,
) -> (Grid, GridCursor) {
    let mut full_styles = styles.clone();
    let mut moving = grid.clone();
    let moved = moving.resize_cols(to, ColumnResize::Reflow, cursor, saved, styles);
    let mut full = grid.clone();
    let rewrapped = full.reflow_cols_rewrapping_all(to, cursor, saved, &mut full_styles);
    let to = format!("{case}, reflowed for {to:?}");
    assert_eq!(
        moved, rewrapped,
        "{to}: the cursor or the saved cursor differs"
    );
    check_same_grid(&moving, &full, &to);
    check_invariants_of(&moving, &to);
    (moving, moved.cursor)
}

/// Panics, naming `to`, where `grid` differs from `expected`: their sizes, a row's cells, wrap and origin flags, shell marks, exit
/// status, folder or zero-width text, a held row's start, the live start, or [`Grid::position_at`] of any point.
pub(crate) fn check_same_grid(grid: &Grid, expected: &Grid, to: &str) {
    let (history, oracle) = (grid.history(), expected.history());
    assert_eq!(history.len(), oracle.len(), "{to}: history lengths differ");
    for (i, (row, expected)) in history.iter().zip(oracle.iter()).enumerate() {
        assert_eq!(
            row_parts(row),
            row_parts(expected),
            "{to}: history row {i} differs"
        );
        assert_eq!(
            history.row_start(i),
            oracle.row_start(i),
            "{to}: history row {i} starts elsewhere"
        );
    }
    assert_eq!(
        grid.start_of(0),
        expected.start_of(0),
        "{to}: the live start differs"
    );
    assert_eq!(grid.size(), expected.size(), "{to}: sizes differ");
    for (i, (row, expected)) in grid.rows().iter().zip(expected.rows()).enumerate() {
        assert_eq!(
            row_parts(row),
            row_parts(expected),
            "{to}: live row {i} differs"
        );
    }
    let held = i64::try_from(history.len()).unwrap_or(i64::MAX);
    for row in -held..i64::from(grid.size().rows()) {
        for col in 0..=grid.size().cols() {
            let point = Point { row, col };
            assert_eq!(
                grid.position_at(point),
                expected.position_at(point),
                "{to}: the position at {point:?} differs"
            );
        }
    }
}

/// Everything a reflow writes into a row: its cells, wrap and origin flags, shell marks, command flags, exit status, folder and each cell's
/// zero-width text.
type RowParts = (
    Vec<Cell>,
    bool,
    bool,
    MarkKinds,
    CommandRow,
    Option<i32>,
    Option<Arc<[u8]>>,
    Vec<String>,
);

fn row_parts(row: &Row) -> RowParts {
    let zero_width = (0..row.len()).map(|col| row.zero_width(col).to_owned());
    (
        row.cells().to_vec(),
        row.wraps(),
        row.is_elsewhere(),
        row.marks(),
        row.command(),
        row.exit_status(),
        row.cwd().cloned(),
        zero_width.collect(),
    )
}

fn check_pairs(row: &Row, which: &str) {
    let cells = row.cells();
    for (col, cell) in cells.iter().enumerate() {
        let text = row.zero_width(col);
        assert_eq!(
            cell.has_extras(),
            !text.is_empty(),
            "{which}: cell {col} has the extras bit {} but zero-width text {text:?}",
            cell.has_extras()
        );
        match cell.kind() {
            CellKind::Wide => assert_eq!(
                cells.get(col + 1).map(|c| c.kind()),
                Some(CellKind::Spacer),
                "{which}: wide cell at {col} has no spacer"
            ),
            CellKind::LeadingSpacer => assert!(
                col + 1 == cells.len() && row.wraps(),
                "{which}: leading spacer at {col} outside the last column of a wrapping row"
            ),
            CellKind::Narrow | CellKind::Spacer => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_scrolls_text_taller_than_the_screen_into_history() {
        let grid = grid(5, 2, 9, &["a", "bcdef+", "gh", "i"]);
        assert_eq!(history_text(&grid), ["a", "bcdef"]);
        assert_eq!(screen_text(&grid), ["gh", "i"]);
        assert_eq!(wrapped(&grid), Vec::<u16>::new());
        let grid = self::grid(5, 3, 9, &["abcde+", "fg"]);
        assert_eq!(wrapped(&grid), [0]);
        check_invariants(&grid);
    }

    #[test]
    fn row_notation_builds_wide_cells_marks_and_spacers() {
        let row = row(5, "a中\u{301}b>+");
        let kinds: Vec<_> = row.cells().iter().map(|cell| cell.kind()).collect();
        assert_eq!(
            kinds,
            [
                CellKind::Narrow,
                CellKind::Wide,
                CellKind::Spacer,
                CellKind::Narrow,
                CellKind::LeadingSpacer
            ]
        );
        assert_eq!(row.zero_width(1), "\u{301}");
        assert!(row.wraps());
    }

    #[test]
    #[should_panic(expected = "has no spacer")]
    fn check_invariants_rejects_a_wide_cell_without_a_spacer() {
        let mut grid = grid(4, 1, 0, &["ab"]);
        grid.rows[0].put(
            3,
            Cell::new('中', StyleId::DEFAULT).with_kind(CellKind::Wide),
        );
        check_invariants(&grid);
    }

    #[test]
    #[should_panic(expected = "has the extras bit")]
    fn check_invariants_rejects_an_extras_bit_without_zero_width_text() {
        let mut grid = grid(4, 1, 0, &["ab"]);
        let cells = grid.rows[0].cells_mut();
        cells[1] = cells[1].with_extras(true);
        check_invariants(&grid);
    }

    #[test]
    #[should_panic(expected = "has the extras bit")]
    fn check_invariants_rejects_zero_width_text_without_its_extras_bit() {
        let mut grid = grid(4, 1, 0, &["a\u{301}b"]);
        let cells = grid.rows[0].cells_mut();
        cells[0] = cells[0].with_extras(false);
        check_invariants(&grid);
    }

    #[test]
    fn check_invariants_accepts_a_mark_on_a_wide_cell() {
        let grid = grid(5, 1, 0, &["a中\u{301}b>+"]);
        assert!(grid.rows[0].cells()[1].has_extras());
        check_invariants(&grid);
    }

    #[test]
    #[should_panic(
        expected = "grid: held row 2 does not start where its line's rows before it sum to"
    )]
    fn check_invariants_rejects_a_kept_start_that_is_not_the_sum() {
        let mut grid = grid(5, 1, 9, &["abcde+", "fghij+", "klmno+", "pq"]);
        assert_eq!(grid.history().len(), 3);
        grid.history.set_start_for_test(2, 11);
        check_invariants(&grid);
    }

    #[test]
    #[should_panic(expected = "grid: live row 1 starts line 268435456, which does not follow")]
    fn check_invariants_rejects_lines_out_of_order() {
        let mut grid = grid(5, 3, 9, &["a", "b", "c"]);
        let first = grid.rows[0].start();
        grid.rows[1].set_start(first);
        check_invariants(&grid);
    }

    #[test]
    #[should_panic(expected = "grid: live row 2 has no number")]
    fn check_invariants_rejects_a_line_without_a_number() {
        let mut grid = grid(5, 3, 9, &["a", "b", "c"]);
        grid.rows[2].set_start(LineOffset::default());
        check_invariants(&grid);
    }

    #[test]
    #[should_panic(expected = "leading spacer")]
    fn check_invariants_rejects_a_leading_spacer_on_a_row_that_does_not_wrap() {
        check_invariants(&grid(4, 1, 0, &["abc>"]));
    }

    #[test]
    #[should_panic(expected = "Alternate: live row 0: leading spacer")]
    fn check_invariants_of_names_the_grid_and_counts_live_rows_from_the_top() {
        check_invariants_of(&grid(4, 2, 0, &["abc>"]), "Alternate");
    }

    #[test]
    #[should_panic(expected = "Primary: history row 0: leading spacer")]
    fn check_invariants_of_counts_history_rows_apart_from_live_rows() {
        check_invariants_of(&grid(4, 1, 5, &["abc>", "d"]), "Primary");
    }
}
