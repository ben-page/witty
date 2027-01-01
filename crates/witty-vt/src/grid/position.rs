//! `Position`: a stable name for a place in a screen's text.

use super::{Grid, Point, Row, ScreenKind};

/// A place in a screen's text, named so that it survives scrolling until the text itself is gone.
///
/// A position is a logical line number plus a cell offset in that line. Line numbers rise down the screen's text, so
/// positions order as the text reads; they are not consecutive, and none is given to two lines. A line keeps its
/// number wherever its rows move: into history, inside a scroll region, down from the top. A position names nothing
/// once its row left the screen without reaching history.
///
/// What a program changes in place can change what a position names. A row that a soft wrap joins to the line above
/// is part of that line from then on, and a line cut in two, by an erase or by rows opening inside it, keeps its
/// number for the first part only. A new width on the alternate screen, which cuts rows, moves the offsets after a
/// soft-wrapped row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Position {
    screen: ScreenKind,
    line: u64,
    offset: u32,
}

impl Position {
    /// Rebuilds a position from its parts, as [`screen`](Self::screen), [`line`](Self::line) and
    /// [`offset`](Self::offset) return them.
    #[must_use]
    pub fn new(screen: ScreenKind, line: u64, offset: u32) -> Self {
        Self {
            screen,
            line,
            offset,
        }
    }

    /// The screen the position is on.
    #[must_use]
    pub fn screen(self) -> ScreenKind {
        self.screen
    }

    /// The number of the position's logical line on its screen.
    #[must_use]
    pub fn line(self) -> u64 {
        self.line
    }

    /// The cells from the start of the line: a wide character counts 2 and a leading spacer 0.
    #[must_use]
    pub fn offset(self) -> u32 {
        self.offset
    }

    /// The position without its screen.
    pub(crate) fn at(self) -> LineOffset {
        LineOffset {
            line: self.line,
            offset: self.offset,
        }
    }
}

/// A place in one grid's text: a logical line and a cell offset in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct LineOffset {
    pub(crate) line: u64,
    pub(crate) offset: u32,
}

impl LineOffset {
    /// Where the row after `row` starts when `row`, which wraps, starts here.
    pub(in crate::grid) fn after(self, row: &Row) -> Self {
        Self {
            line: self.line,
            offset: self.offset.saturating_add(row.content_len()),
        }
    }
}

impl Grid {
    /// The text position of `point`; `None` off the grid or when the offset would pass `u32::MAX`.
    pub(crate) fn position_at(&self, point: Point) -> Option<LineOffset> {
        if point.col >= self.size.cols() {
            return None;
        }
        let start = if point.row >= 0 {
            let row = usize::try_from(point.row).ok()?;
            (row < self.rows.len()).then(|| self.start_of(row))?
        } else {
            let back = usize::try_from(point.row.unsigned_abs()).ok()?;
            let index = self.history.len().checked_sub(back)?;
            self.history.row_start(index)?
        };
        Some(LineOffset {
            line: start.line,
            offset: start.offset.checked_add(u32::from(point.col))?,
        })
    }

    /// Where the text at `at` is now; `None` when it was evicted, cleared or removed, or is not written yet. An offset
    /// past the end of its line is on the line's last row, in the last column it can be.
    pub(crate) fn locate(&self, at: LineOffset) -> Option<Point> {
        self.locate_past(at).map(|(point, _)| point)
    }

    /// Like [`locate`](Self::locate), and whether `at` lies past its row's last cell: true when the column was
    /// clamped to the last one.
    pub(crate) fn locate_past(&self, at: LineOffset) -> Option<(Point, bool)> {
        let last_col = self.size.cols().saturating_sub(1);
        let point = |row, start: LineOffset| {
            let (col, past) = u16::try_from(at.offset.saturating_sub(start.offset))
                .ok()
                .filter(|&col| col <= last_col)
                .map_or((last_col, true), |col| (col, false));
            (Point { row, col }, past)
        };
        if self.rows.first().is_none_or(|top| at < top.start()) {
            let index = self.history.find(at)?;
            let start = self.history.row_start(index)?;
            let row = i64::try_from(index).ok()? - i64::try_from(self.history.len()).ok()?;
            return Some(point(row, start));
        }
        self.live_starts()
            .zip(&self.rows)
            .zip(0_i64..)
            .take_while(|((start, _), _)| *start <= at)
            .find(|((start, row), _)| {
                at.line == start.line && (!row.wraps() || at.offset < start.after(row).offset)
            })
            .map(|((start, _), row)| point(row, start))
    }

    /// Where each live row starts, top first.
    fn live_starts(&self) -> impl Iterator<Item = LineOffset> {
        let mut goes_on = None;
        self.rows.iter().map(move |row| {
            let start = goes_on.unwrap_or_else(|| row.start());
            goes_on = row.wraps().then(|| start.after(row));
            start
        })
    }

    /// The live row that the line of live row `row` starts on, or goes on from above the screen.
    #[inline]
    pub(super) fn head_of(&self, row: usize) -> usize {
        // Nearly every row is the first of its line.
        if row == 0 || !self.rows[row - 1].wraps() {
            return row;
        }
        self.head_above(row - 1)
    }

    /// [`head_of`](Self::head_of) by a walk over the rows above.
    fn head_above(&self, row: usize) -> usize {
        (1..=row)
            .rev()
            .find(|&row| !self.rows[row - 1].wraps())
            .unwrap_or(0)
    }

    /// Where live row `row` starts, counted from the row its line starts on.
    pub(super) fn start_of(&self, row: usize) -> LineOffset {
        let head = self.head_of(row);
        if head == row {
            return self.rows[row].start();
        }
        self.rows[head..row]
            .iter()
            .fold(self.rows[head].start(), LineOffset::after)
    }

    /// The number of the line that the row above live row `row` is on; `None` when no row is held above it.
    #[inline]
    pub(super) fn line_above(&self, row: usize) -> Option<u64> {
        let above = match row.checked_sub(1) {
            Some(above) => &self.rows[self.head_of(above)],
            None => self.history.newest()?,
        };
        Some(above.start().line)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Cell, CellKind};
    use super::*;
    use crate::grid::testing::{at as lo, check_invariants, grid, row};

    fn pt(row: i64, col: u16) -> Point {
        Point { row, col }
    }

    #[test]
    fn a_wrapped_line_has_one_number() {
        // The row "fg" is on opened with the grid, as a line of its own: the wrap took it.
        let grid = grid(5, 3, 10, &["abcde+", "fg", "h"]);
        assert_eq!(grid.position_at(pt(0, 2)), Some(lo(0, 2)));
        assert_eq!(grid.position_at(pt(1, 1)), Some(lo(0, 6)));
        assert_eq!(grid.position_at(pt(2, 0)), Some(lo(2, 0)));
    }

    #[test]
    fn history_rows_keep_their_numbers() {
        let mut grid = grid(5, 3, 10, &["abcde+", "fg", "h"]);
        grid.scroll_up(0..=2, 2, Cell::BLANK);
        assert_eq!(grid.position_at(pt(-2, 2)), Some(lo(0, 2)));
        assert_eq!(grid.position_at(pt(-1, 1)), Some(lo(0, 6)));
        assert_eq!(grid.position_at(pt(0, 0)), Some(lo(2, 0)));
    }

    #[test]
    fn locate_inverts_position_at() {
        let grid = grid(5, 3, 10, &["ab", "cdefg+", "hi", "中x", "jklm>+", "中"]);
        assert_eq!(grid.history().len(), 3);
        for row in -3..3 {
            for col in 0..5 {
                let point = pt(row, col);
                let cell = if row < 0 {
                    grid.history().get(usize::try_from(3 + row).unwrap())
                } else {
                    grid.rows().get(usize::try_from(row).unwrap())
                }
                .map(|r| r.cells()[usize::from(col)].kind());
                if cell == Some(CellKind::LeadingSpacer) {
                    continue;
                }
                let at = grid.position_at(point).unwrap();
                assert_eq!(grid.locate(at), Some(point), "{point:?}");
            }
        }
        check_invariants(&grid);
    }

    #[test]
    fn a_leading_spacer_cell_names_the_next_row_start() {
        let grid = grid(5, 2, 0, &["abcd>+", "中"]);
        assert_eq!(grid.position_at(pt(0, 4)), Some(lo(0, 4)));
        assert_eq!(grid.position_at(pt(1, 0)), Some(lo(0, 4)));
        assert_eq!(grid.locate(lo(0, 4)), Some(pt(1, 0)));
    }

    #[test]
    fn offsets_in_blank_space_locate_on_the_last_row() {
        let grid = grid(5, 1, 0, &["ab"]);
        assert_eq!(grid.locate(lo(0, 4)), Some(pt(0, 4)));
        assert_eq!(grid.locate(lo(0, 99)), Some(pt(0, 4)));
    }

    #[test]
    fn out_of_range_points_have_no_position() {
        let grid = grid(5, 2, 10, &["a", "b", "c"]);
        assert_eq!(grid.history().len(), 1);
        assert_eq!(grid.position_at(pt(2, 0)), None);
        assert_eq!(grid.position_at(pt(0, 5)), None);
        assert_eq!(grid.position_at(pt(-2, 0)), None);
        assert_eq!(grid.position_at(pt(-1, 0)), Some(lo(0, 0)));
    }

    #[test]
    fn evicted_text_has_no_location() {
        let grid = grid(5, 1, 1, &["a", "b", "c"]);
        assert_eq!(grid.locate(lo(0, 0)), None);
        assert_eq!(grid.locate(lo(1, 0)), Some(pt(-1, 0)));
    }

    #[test]
    fn unwritten_numbers_have_no_location() {
        let grid = grid(5, 2, 0, &["a"]);
        assert_eq!(grid.locate(lo(5, 0)), None);
    }

    #[test]
    fn a_partial_region_scroll_keeps_numbers_below_the_margin() {
        let mut grid = grid(5, 3, 10, &["a", "b", "c"]);
        let at = grid.position_at(pt(2, 0)).unwrap();
        grid.scroll_up(0..=1, 1, Cell::BLANK);
        assert!(grid.history().is_empty());
        assert_eq!(grid.locate(at), Some(pt(2, 0)));
    }

    #[test]
    fn scroll_up_numbers_rows_in_order() {
        let mut grid = grid(5, 3, 10, &["a", "b", "c"]);
        grid.scroll_up(0..=2, 2, Cell::BLANK);
        assert_eq!(grid.history().row_start(0), Some(lo(0, 0)));
        assert_eq!(grid.history().row_start(1), Some(lo(1, 0)));
        assert_eq!(grid.start_of(0), lo(2, 0));
    }

    #[test]
    fn locate_deep_in_a_long_line() {
        let mut grid = grid(10, 2, 10_000, &[]);
        grid.reset();
        for i in 0..5_000 {
            let mut row = row(10, "xxxxxxxxxx");
            row.set_wraps(i != 4_999);
            row.set_start(lo(0, i * 10));
            grid.history.push(row);
        }
        assert_eq!(grid.locate(lo(0, 45_678)), Some(pt(-433, 8)));
        assert_eq!(grid.position_at(pt(-433, 8)), Some(lo(0, 45_678)));
    }

    #[test]
    fn offsets_past_u32_max_have_no_position() {
        let mut grid = grid(5, 1, 0, &["abcde"]);
        grid.rows[0].set_start(lo(0, u32::MAX - 3));
        assert_eq!(grid.position_at(pt(0, 3)), Some(lo(0, u32::MAX)));
        assert_eq!(grid.position_at(pt(0, 4)), None);
    }

    #[test]
    fn position_parts_round_trip() {
        let position = Position::new(ScreenKind::Alternate, 7, 3);
        assert_eq!(position.screen(), ScreenKind::Alternate);
        assert_eq!(position.line(), 7);
        assert_eq!(position.offset(), 3);
        assert_eq!(position.at(), LineOffset { line: 7, offset: 3 });
        let low = Position::new(ScreenKind::Primary, 1, 9);
        let high = Position::new(ScreenKind::Primary, 2, 0);
        let other = Position::new(ScreenKind::Alternate, 0, 0);
        assert!(low < high && high < other);
        assert!(size_of::<Position>() <= 16);
    }
}
