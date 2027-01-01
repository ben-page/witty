//! Storage: cells, styles, rows, history and damage tracking, with the primitives that keep their invariants.

mod cell;
mod damage;
mod history;
mod link;
mod numbers;
mod position;
mod reflow;
mod row;
mod style;
#[cfg(test)]
pub(crate) mod testing;

use std::mem;
use std::ops::{Range, RangeInclusive};

pub use cell::{Cell, CellKind};
pub use damage::DamageReport;
pub use history::History;
pub use link::LinkId;
#[cfg(test)]
pub(crate) use link::ObservedLink;
pub(crate) use link::{Link, Links, Refused};
pub(crate) use position::LineOffset;
pub use position::Position;
pub(crate) use reflow::{ColumnResize, GridCursor, SavedPlace};
pub(crate) use row::CommandRow;
pub(crate) use row::MAX_ZERO_WIDTH_PER_CELL;
#[cfg(test)]
pub(crate) use row::ObservedRow;
pub use row::{MarkKinds, Row};
#[cfg(test)]
pub(crate) use style::COLLECT_FLOOR;
pub use style::{Attrs, Blink, Color, Style, StyleId, Styles, Underline};

use crate::config::Size;
use damage::Damage;
use numbers::{LineNumbers, Opening};

/// Which of a terminal's two screens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ScreenKind {
    /// The main screen, which keeps scrollback.
    #[default]
    Primary,
    /// The alternate screen of full-screen programs.
    Alternate,
}

/// A position in a screen's text. Row 0 is the top of the live screen; history rows are negative.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Point {
    /// The row: 0 is the top of the live screen, negative rows are history.
    pub row: i64,
    /// The column.
    pub col: u16,
}

/// A screen's rows, its scrollback, the numbers of its lines and which rows changed.
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub struct Grid {
    rows: Vec<Row>,
    size: Size,
    history: History,
    numbers: LineNumbers,
    damage: Damage,
}

impl Grid {
    /// A blank grid of `size` keeping up to `scrollback` rows of history.
    pub(crate) fn new(size: Size, scrollback: usize) -> Self {
        let rows = (0..size.rows())
            .map(|_| Row::new(usize::from(size.cols()), Cell::BLANK))
            .collect();
        let mut grid = Self {
            rows,
            size,
            history: History::new(scrollback),
            numbers: LineNumbers::new(),
            damage: Damage::new(size.rows()),
        };
        grid.number_lines(0, Opening::Below);
        grid
    }

    /// The grid's size.
    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    /// The live rows, top first.
    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The rows that scrolled off the top.
    #[must_use]
    pub fn history(&self) -> &History {
        &self.history
    }

    /// The live row `row`, for writing; it is marked damaged. `row` must be on the screen.
    pub(crate) fn row_mut(&mut self, row: u16) -> &mut Row {
        self.damage.mark(row);
        &mut self.rows[usize::from(row)]
    }

    /// The row at `row` of [`Point`], live or in history.
    pub(crate) fn row_at(&self, row: i64) -> Option<&Row> {
        match usize::try_from(row) {
            Ok(live) => self.rows.get(live),
            Err(_) => self.history.get(self.history_index(row)?),
        }
    }

    /// Sets what the row at `row` of [`Point`] is to its command. The row is not damaged: its cells are the same.
    pub(crate) fn set_command(&mut self, row: i64, command: CommandRow) {
        let row = match usize::try_from(row) {
            Ok(live) => self.rows.get_mut(live),
            Err(_) => self
                .history_index(row)
                .and_then(|index| self.history.get_mut(index)),
        };
        if let Some(row) = row {
            row.set_command(command);
        }
    }

    fn history_index(&self, row: i64) -> Option<usize> {
        self.history
            .len()
            .checked_sub(usize::try_from(row.unsigned_abs()).ok()?)
    }

    /// Sets the tab-start bit of a cell. The bit is invisible, so the row is not damaged.
    pub(crate) fn set_tab_start(&mut self, row: u16, col: usize) {
        self.rows[usize::from(row)].set_tab_start(col);
    }

    /// Marks every row damaged.
    pub(crate) fn mark_all(&mut self) {
        self.damage.mark_all();
    }

    /// Appends the damaged rows to `out` and clears the damage; returns whether every row was damaged.
    pub(crate) fn take_damage(&mut self, out: &mut Vec<u16>) -> bool {
        self.damage.take(out)
    }

    /// Blanks the other half of the wide character that the cell at (`row`, `col`) is half of, keeping its
    /// style. Does nothing when the cell is not half of a pair.
    pub(crate) fn clear_wide_pair(&mut self, row: u16, col: u16) {
        let col = usize::from(col);
        let cells = self.rows[usize::from(row)].cells();
        let other = match cells.get(col).map(|cell| cell.kind()) {
            Some(CellKind::Wide) => col + 1,
            Some(CellKind::Spacer) if col > 0 => col - 1,
            _ => return,
        };
        let Some(&cell) = cells.get(other) else {
            return;
        };
        self.row_mut(row)
            .fill(other..other + 1, Cell::new(' ', cell.style()));
    }

    /// Clear both halves of a wide glyph crossing a rectangle edge.
    pub(crate) fn split_pair(&mut self, row: u16, col: u16, blank: Cell) {
        let col = usize::from(col);
        if self.rows[usize::from(row)]
            .cells()
            .get(col)
            .is_some_and(|c| c.kind() == CellKind::Spacer)
        {
            self.row_mut(row)
                .fill(col.saturating_sub(1)..col + 1, blank);
        }
    }

    /// Rotate the middle of each row without moving the outer columns,
    /// saving lines to history, or joining unrelated text in a soft wrap.
    pub(crate) fn scroll_columns(
        &mut self,
        rows: RangeInclusive<u16>,
        cols: RangeInclusive<u16>,
        n: u16,
        blank: Cell,
        up: bool,
    ) {
        let Some((top, len, shift)) = self.region_shift(&rows, n) else {
            return;
        };
        for row in rows {
            self.split_pair(row, *cols.start(), blank);
            self.split_pair(row, *cols.end() + 1, blank);
            self.end_line(row);
            self.row_mut(row).end_line();
        }
        let cols = usize::from(*cols.start())..usize::from(*cols.end()) + 1;
        for offset in 0..len - shift {
            let low = if up {
                top + offset
            } else {
                top + len - shift - 1 - offset
            };
            let (a, b) = self.rows.split_at_mut(low + shift);
            if up {
                a[low].copy_columns(&b[0], cols.clone());
            } else {
                b[0].copy_columns(&a[low], cols.clone());
            }
        }
        let start = if up { top + len - shift } else { top };
        for row in &mut self.rows[start..start + shift] {
            row.fill(cols.clone(), blank);
        }
    }

    /// Scrolls `region` up by `n` rows, blanking the rows that open at the bottom with `blank`. The rows
    /// that leave go to history, top first, only when `region` is the whole grid, and keep their soft-wrap flags.
    /// A live row whose continuation moved away stops wrapping, and so does the newest history row when a region at
    /// the top scrolls without reaching history. Every row that stays keeps its line's number, unless its line is
    /// cut from the part above it.
    pub(crate) fn scroll_up(&mut self, region: RangeInclusive<u16>, n: u16, blank: Cell) {
        self.shift_up(region, n, blank, false);
    }

    /// Scrolls `region` up by one row for a soft wrap: the row that was last in `region` moves up and keeps wrapping,
    /// continuing on the row that opened below it. A row that scrolls out of a one-row region has nowhere to be moved
    /// to: it keeps the flag when that region is the whole screen and the row enters history.
    ///
    /// `region` must lie on the grid with its top at or above its bottom.
    pub(crate) fn scroll_up_continuing(&mut self, region: RangeInclusive<u16>, blank: Cell) {
        let bottom = usize::from(*region.end());
        // A flag left from earlier text goes first, without ending the line: that would blank a leading spacer the
        // wrap has just put there.
        if self.rows[bottom].wraps() {
            self.rows[bottom].set_wraps(false);
            if let Some(below) = self.rows.get_mut(bottom + 1) {
                below.set_start(LineOffset::default());
            }
        }
        if self.rows.len() == 1 {
            self.rows[bottom].set_wraps(true);
        }
        self.shift_up(region, 1, blank, true);
    }

    /// [`scroll_up`](Self::scroll_up); with `continuing`, the first row that opens goes on with the row above it.
    fn shift_up(&mut self, region: RangeInclusive<u16>, n: u16, blank: Cell, continuing: bool) {
        let Some((top, len, n)) = self.region_shift(&region, n) else {
            return;
        };
        if len == self.rows.len() {
            self.scroll_into_history(n, blank, continuing);
        } else {
            let (bottom, opened) = (top + len, top + len - n);
            let mut cut = self.remove_lines(top..top + n);
            if n < len {
                cut |= self.cut_above(bottom);
            }
            self.rows[top..bottom].rotate_left(n);
            if cut || continuing {
                self.blank_rows(opened..bottom, blank);
                if continuing && n < len {
                    self.rows[opened - 1].set_wraps(true);
                }
                self.number_lines(top, Opening::Below);
                // The rows that opened, and the row below the region if its line was cut.
                self.number_lines(opened + usize::from(continuing && n < len), Opening::Below);
            } else {
                self.open_rows(opened..bottom, blank, Opening::Below);
            }
        }
        self.damage
            .mark_range(*region.start()..region.end().saturating_add(1));
    }

    /// Scrolls the whole screen up by `n` rows, 1 to its height, into history. The rows that open go below every
    /// other, so their numbers need no search and no other row is looked at.
    fn scroll_into_history(&mut self, n: usize, blank: Cell, continuing: bool) {
        let len = self.rows.len();
        let cols = usize::from(self.size.cols());
        // Where the first row that opens starts, if it goes on with a line in history.
        let mut goes_on = self.settle_top_rows(n);
        self.rows.rotate_left(n);
        let opened = len - n;
        if let Some(last) = opened.checked_sub(1) {
            // The last row has no row below it to go on with, except when it wraps now.
            if self.rows[last].wraps() {
                self.rows[last].end_line();
            }
            self.rows[last].set_wraps(continuing);
        }
        for slot in &mut self.rows[opened..] {
            let leaving = mem::replace(slot, Row::new(0, blank));
            if let Some(gone) = self.history.push(leaving) {
                self.numbers.note_left(&gone);
                *slot = gone;
            }
            slot.reset(cols, blank);
            slot.set_start(goes_on.take().unwrap_or_default());
        }
        if continuing && opened > 0 {
            return;
        }
        self.number_lines(opened, Opening::Below);
    }

    /// Scrolls `region` down by `n` rows, blanking the rows that open at the top with `blank`. Rows
    /// that leave are dropped. A live row whose continuation moved away stops wrapping, and so does the newest
    /// history row when the region starts at row 0. Every row that stays keeps its line's number, unless its line is
    /// cut from the part above it.
    pub(crate) fn scroll_down(&mut self, region: RangeInclusive<u16>, n: u16, blank: Cell) {
        let Some((top, len, n)) = self.region_shift(&region, n) else {
            return;
        };
        let bottom = top + len;
        let cut = self.remove_lines(bottom - n..bottom);
        let cut_top = n < len && self.cut_above(top);
        self.rows[top..bottom].rotate_right(n);
        if cut || cut_top {
            self.blank_rows(top..top + n, blank);
            // The rows that opened, and the first row moved down if its line was cut; then the row below the region.
            self.number_lines(top, Opening::Above);
            self.number_lines(bottom, Opening::Below);
        } else {
            self.open_rows(top..top + n, blank, Opening::Above);
        }
        self.damage
            .mark_range(*region.start()..region.end().saturating_add(1));
    }

    /// Makes `rows` blank rows, each a line that has no number yet.
    fn blank_rows(&mut self, rows: Range<usize>, blank: Cell) {
        let cols = usize::from(self.size.cols());
        for row in &mut self.rows[rows] {
            row.reset(cols, blank);
            row.set_start(LineOffset::default());
        }
    }

    /// The region as (first row, row count, rows to shift clamped to the count); `None` if there is nothing to move.
    fn region_shift(&self, region: &RangeInclusive<u16>, n: u16) -> Option<(usize, usize, usize)> {
        let top = usize::from(*region.start());
        let bottom = usize::from(*region.end()).min(self.rows.len().checked_sub(1)?);
        let len = (bottom + 1).checked_sub(top).filter(|&len| len > 0)?;
        let n = usize::from(n).min(len);
        (n > 0).then_some((top, len, n))
    }
}

#[cfg(test)]
impl Grid {
    /// The text of live row `row`, for tests: no spacers or marks, trailing spaces trimmed.
    pub(crate) fn text(&self, row: u16) -> String {
        self.rows[usize::from(row)].text()
    }

    /// The grid as a state round trip compares it, its cells' styles resolved by `resolve`.
    pub(crate) fn observe<S>(&self, resolve: &impl Fn(StyleId) -> S) -> ObservedGrid<S> {
        // `size` is the config's, which the round trip compares once. `damage` is what the host has yet to draw:
        // a new server starts fully damaged, so it is not carried (`docs/engineering/witty-vt/state-writer.md`).
        // `numbers` name positions, which do not outlive the host that held them.
        let Self {
            rows,
            size: _,
            history,
            numbers: _,
            damage: _,
        } = self;
        ObservedGrid {
            history: history.observe(resolve),
            rows: rows.iter().map(|row| row.observe(resolve)).collect(),
        }
    }
}

/// What a state round trip compares of a grid: its history rows, oldest first, then its live rows.
#[cfg(test)]
#[derive(Debug, PartialEq)]
pub(crate) struct ObservedGrid<S> {
    pub(crate) history: Vec<ObservedRow<S>>,
    pub(crate) rows: Vec<ObservedRow<S>>,
}

#[cfg(test)]
mod tests;
