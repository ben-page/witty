//! Resizing a grid: the rows keeping the text below the cursor where they can, the columns by reflow or truncation.

mod rewrap;

use std::ops::RangeInclusive;
use std::{iter, mem};

use super::numbers::Opening;
use super::{Cell, CellKind, Grid, LineOffset, Row, Styles};
use crate::config::Size;
use rewrap::{Rewrapped, Rewrapper, take_row};

/// A cursor as the grid sees it: a place on the screen and whether the next character wraps first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GridCursor {
    pub(crate) row: u16,
    pub(crate) col: u16,
    pub(crate) pending_wrap: bool,
}

impl GridCursor {
    /// The column the next character goes to: one past the cursor's when a wrap is pending.
    fn next_col(self) -> u32 {
        u32::from(self.col) + u32::from(self.pending_wrap)
    }
}

/// A saved cursor's place while a resize is under way: the rows change after the columns and can make room for it, so
/// it is put on the screen ([`on_screen`](Self::on_screen)) only once both are done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SavedPlace {
    /// Counted from the top of the screen: negative in history, past the last row for a row the resize dropped.
    pub(crate) row: i64,
    pub(crate) col: u16,
    pub(crate) pending_wrap: bool,
}

impl SavedPlace {
    /// The place with its row clamped to a screen of `rows` rows (at least 1); the column is kept.
    pub(crate) fn on_screen(self, rows: u16) -> GridCursor {
        let last = rows - 1;
        GridCursor {
            row: u16::try_from(self.row.max(0)).map_or(last, |row| row.min(last)),
            col: self.col,
            pending_wrap: self.pending_wrap,
        }
    }
}

impl From<GridCursor> for SavedPlace {
    fn from(cursor: GridCursor) -> Self {
        Self {
            row: i64::from(cursor.row),
            col: cursor.col,
            pending_wrap: cursor.pending_wrap,
        }
    }
}

/// Where a column change put the cursor and the saved cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ColsResized {
    pub(crate) cursor: GridCursor,
    pub(crate) saved: Option<SavedPlace>,
}

/// What a column change does to the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColumnResize {
    /// Soft-wrapped lines are re-split at the new width.
    Reflow,
    /// Every row is cut or padded at the new width.
    Truncate,
}

/// The cursor after a row change, and how far the text moved under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RowsResized {
    pub(crate) cursor: GridCursor,
    /// Rows pulled back from history (positive) or pushed into it (negative).
    pub(crate) moved: i32,
}

impl Grid {
    /// Gives the grid `rows` rows. Shrinking loses as little text as it can while `cursor` keeps its row: it drops
    /// blank rows below the cursor first, then pushes top rows into history (a grid with no history drops them),
    /// and drops rows below the cursor that hold text only when the cursor has reached the top. Growing pulls rows
    /// back from history, then appends blank ones. Damages every row.
    #[must_use]
    pub(crate) fn resize_rows(&mut self, rows: u16, cursor: GridCursor) -> RowsResized {
        let old = self.size.rows();
        let (cursor_row, moved) = if rows < old {
            let blank_below = self
                .rows
                .iter()
                .skip(usize::from(cursor.row) + 1)
                .rev()
                .take_while(|row| row.is_blank())
                .count();
            let trimmed = u16::try_from(blank_below).unwrap_or(u16::MAX);
            let pushed = (old - rows).saturating_sub(trimmed).min(cursor.row);
            self.settle_top_rows(usize::from(pushed));
            for row in self.rows.drain(..usize::from(pushed)) {
                if let Some(gone) = self.history.push(row) {
                    self.numbers.note_left(&gone);
                }
            }
            self.rows.truncate(usize::from(rows));
            if let Some(last) = self.rows.last_mut() {
                last.end_line();
            }
            (cursor.row - pushed, -i32::from(pushed))
        } else {
            let wanted = usize::from(rows - old);
            let mut pulled = 0_u16;
            while usize::from(pulled) < wanted {
                let Some(row) = self.history.pop_newest() else {
                    break;
                };
                self.rows.insert(0, row);
                pulled += 1;
            }
            let cols = usize::from(self.size.cols());
            let opened = self.rows.len();
            self.rows
                .resize_with(usize::from(rows), || Row::new(cols, Cell::BLANK));
            self.number_lines(opened, Opening::Below);
            (cursor.row + pulled, i32::from(pulled))
        };
        self.set_size(Size::new(self.size.cols(), rows));
        RowsResized {
            cursor: GridCursor {
                row: cursor_row,
                ..cursor
            },
            moved,
        }
    }

    /// Gives the grid the columns of `to`, the size the resize ends with, and returns where `cursor` and the saved
    /// cursor `saved` go. `saved` never changes where text goes. A reflow keeps on the screen the text `to` has room
    /// for, so it can leave the grid with more rows than it had, at most the rows of `to`;
    /// [`resize_rows`](Self::resize_rows) gives it the rest. Damages every row. A reflow interns in `styles` the style
    /// of the leading spacers it makes.
    #[must_use]
    pub(crate) fn resize_cols(
        &mut self,
        to: Size,
        how: ColumnResize,
        cursor: GridCursor,
        saved: Option<GridCursor>,
        styles: &mut Styles,
    ) -> ColsResized {
        match how {
            ColumnResize::Reflow => self.reflow_cols(to, cursor, saved, styles, Rewrapper::new),
            ColumnResize::Truncate => self.truncate_cols(to.cols(), cursor, saved),
        }
    }

    /// [`resize_cols`](Self::resize_cols) by reflow, rewriting every row, as the reflow did before a row that fits
    /// the new width was moved: the oracle a moving reflow is compared with.
    #[cfg(test)]
    pub(in crate::grid) fn reflow_cols_rewrapping_all(
        &mut self,
        to: Size,
        cursor: GridCursor,
        saved: Option<GridCursor>,
        styles: &mut Styles,
    ) -> ColsResized {
        self.reflow_cols(to, cursor, saved, styles, Rewrapper::rewrapping_all)
    }

    /// Records the size the rows now have and damages every row.
    fn set_size(&mut self, size: Size) {
        self.size = size;
        self.damage.resize(size.rows());
    }

    /// Re-splits every soft-wrapped line, scrollback included, at `to`'s columns, with the rewrapper `rewrapper` makes;
    /// a line that is one row and fits them is moved, not rewritten ([`Rewrapper`]). The screen keeps the text at its
    /// top where it can, and the cursor stays on its character. The screen has room for the larger of the grid's rows
    /// and `to`'s; rows past that go to history, or are dropped below a cursor on the top row. The grid ends with as
    /// many rows as its text needs, never fewer than it had.
    ///
    /// The saved cursor stays on its character too, wherever that goes; below the used rows
    /// ([`used_rows`](Self::used_rows)) it keeps its distance from the last of them. Only `cursor` decides which rows
    /// are used and where the screen starts.
    fn reflow_cols<'s>(
        &mut self,
        to: Size,
        cursor: GridCursor,
        saved: Option<GridCursor>,
        styles: &'s mut Styles,
        rewrapper: fn(u16, &'s mut Styles) -> Rewrapper<'s>,
    ) -> ColsResized {
        let cols = to.cols();
        let old_rows = self.size.rows();
        let used = self.used_rows(cursor.row);
        let top = self.start_of(0);
        let cursor_at = self.next_print_at(cursor);
        let saved = saved.map(|saved| (saved, self.next_print_at(saved)));

        let held = self.history.take_rows();
        let mut rewrapper = rewrapper(cols, styles);
        let mut screen = mem::take(&mut self.rows);
        // Trailing blanks cannot move text or the cursor. Remember their flags and their lines' numbers in order
        // while recycling the buffers, in case the screen still has room for them.
        let mut flagged = Vec::new();
        let blanks: Vec<_> = screen[used..].iter().map(Row::start).collect();
        for (offset, row) in screen.drain(used..).enumerate() {
            if row.is_elsewhere() {
                flagged.push(offset);
            }
            rewrapper.recycle(row);
        }
        for row in held.into_iter().chain(screen) {
            rewrapper.push(row);
        }
        let Rewrapped {
            rows: mut out,
            mut spare,
        } = rewrapper.finish();

        // `out` is never empty: `used_rows` is at least 1, so at least one row was pushed. `holding` and
        // `place_screen` keep `cursor_row` and `screen_top` inside it.
        let holding = |at: LineOffset| {
            out.partition_point(|row| row.start() <= at)
                .saturating_sub(1)
        };
        // The row holding a place in the text, and how far into the row the place is.
        let in_text = |at: LineOffset| {
            let row = holding(at);
            (row, at.offset.saturating_sub(out[row].start().offset))
        };
        let cursor_to = in_text(cursor_at);
        let saved_to = saved.map(
            |(saved, at)| match usize::from(saved.row).checked_sub(used) {
                Some(below) => (out.len() + below, saved.next_col()),
                None => in_text(at),
            },
        );
        let cursor_row = cursor_to.0;
        let room = old_rows.max(to.rows());
        let (screen_top, kept_rows) =
            place_screen(out.len(), holding(top), cursor_row, old_rows..=room);
        self.rows = out.split_off(screen_top);
        self.rows.truncate(usize::from(kept_rows));
        if let Some(last) = self.rows.last_mut() {
            last.end_line();
        }
        self.history
            .rebuild(out, |gone| self.numbers.note_left(&gone));
        let kept_rows = self.pad_reflow(to, kept_rows, &flagged, &blanks, &mut spare);
        self.set_size(Size::new(cols, kept_rows));

        let place = |(row, offset): (usize, u32)| {
            let (col, pending_wrap) = column_at(offset, cols);
            SavedPlace {
                row: signed(row) - signed(screen_top),
                col,
                pending_wrap,
            }
        };
        ColsResized {
            cursor: place(cursor_to).on_screen(kept_rows),
            saved: saved_to.map(place),
        }
    }

    /// Pads the reflowed text to the required height, with the numbers `blanks` that the blank rows below it had.
    /// When growing, keep additional flagged blanks only in space left after `resize_rows` pulls history back.
    fn pad_reflow(
        &mut self,
        to: Size,
        kept: u16,
        flagged: &[usize],
        blanks: &[LineOffset],
        spare: &mut Vec<Row>,
    ) -> u16 {
        let start = self.rows.len();
        let room = usize::from(to.rows()).saturating_sub(self.history.len());
        let through = flagged.last().map_or(start, |last| start + last + 1);
        let height = kept.max(u16::try_from(through.min(room)).unwrap_or(to.rows()));
        self.rows.resize_with(usize::from(height), || {
            take_row(spare, usize::from(to.cols()))
        });
        // A spare row still has the start it had. Blanks past the ones there were are new lines.
        let numbered = start + blanks.len();
        let blanks = blanks
            .iter()
            .copied()
            .chain(iter::repeat(LineOffset::default()));
        for (row, blank) in self.rows[start..].iter_mut().zip(blanks) {
            row.set_start(blank);
        }
        self.number_lines(numbered, Opening::Below);
        for offset in flagged {
            if let Some(row) = self.rows.get_mut(start + offset) {
                row.set_elsewhere(true);
            }
        }
        height
    }

    /// Where in the text the next character printed at `cursor` goes.
    fn next_print_at(&self, cursor: GridCursor) -> LineOffset {
        let start = self.start_of(usize::from(cursor.row).min(self.rows.len() - 1));
        LineOffset {
            offset: start.offset.saturating_add(cursor.next_col()),
            ..start
        }
    }

    /// The number of top screen rows holding text: through the cursor row or the last row with content, and on
    /// through the rows that line wraps onto.
    fn used_rows(&self, cursor_row: u16) -> usize {
        let content = self.rows.iter().rposition(|row| !row.is_blank());
        let mut last = content.unwrap_or(0).max(usize::from(cursor_row));
        while self.rows[last].wraps() && last + 1 < self.rows.len() {
            last += 1;
        }
        last + 1
    }

    /// Cuts or pads every row at `cols` and clamps the columns of the cursor and the saved cursor.
    fn truncate_cols(
        &mut self,
        cols: u16,
        cursor: GridCursor,
        saved: Option<GridCursor>,
    ) -> ColsResized {
        let width = usize::from(cols);
        debug_assert!(
            self.history.is_empty(),
            "truncating columns needs an empty history: only the alternate grid does it"
        );
        self.rows.iter_mut().for_each(|row| cut_row(row, width));
        self.set_size(Size::new(cols, self.size.rows()));
        ColsResized {
            cursor: truncated(cursor, cols),
            saved: saved.map(|saved| truncated(saved, cols).into()),
        }
    }
}

/// The first of `len` reflowed rows on the screen, and how many rows the screen then has, within `rows`. The screen
/// starts at `old_top`, the row holding the old screen's top text, or further down when the rows from there do not
/// fit, but never below `cursor_row`.
fn place_screen(
    len: usize,
    old_top: usize,
    cursor_row: usize,
    rows: RangeInclusive<u16>,
) -> (usize, u16) {
    let (fewest, most) = rows.into_inner();
    let top = old_top
        .max(len.saturating_sub(usize::from(most)))
        .min(cursor_row);
    let kept = u16::try_from(len - top).unwrap_or(most).clamp(fewest, most);
    (top, kept)
}

fn signed(row: usize) -> i64 {
    i64::try_from(row).unwrap_or(i64::MAX)
}

/// The column, and whether a wrap is pending there, of a cursor whose next character goes `offset` columns past the
/// start of a row `cols` wide: one past the last column is a pending wrap, further right is the last column.
fn column_at(offset: u32, cols: u16) -> (u16, bool) {
    match u16::try_from(offset) {
        Ok(col) if col < cols => (col, false),
        _ => (cols - 1, offset == u32::from(cols)),
    }
}

/// `cursor` after its row was cut or padded at `cols`: a pending wrap that fits the new width is a plain column,
/// and a column that does not fit is the last one, where a pending wrap stays pending.
fn truncated(cursor: GridCursor, cols: u16) -> GridCursor {
    let logical = cursor.col + u16::from(cursor.pending_wrap);
    if logical < cols {
        GridCursor {
            col: logical,
            pending_wrap: false,
            ..cursor
        }
    } else {
        GridCursor {
            col: cols - 1,
            ..cursor
        }
    }
}

/// Makes `row` `cols` cells wide. A wide head left without its spacer, or a leading spacer no longer in the last
/// column, becomes a blank in its style.
fn cut_row(row: &mut Row, cols: usize) {
    row.resize(cols, Cell::BLANK);
    for col in 0..cols {
        let cell = row.cells()[col];
        let broken = match cell.kind() {
            CellKind::Wide => col + 1 == cols,
            CellKind::LeadingSpacer => col + 1 != cols,
            CellKind::Narrow | CellKind::Spacer => false,
        };
        if broken {
            row.fill(col..col + 1, Cell::new(' ', cell.style()));
        }
    }
}

#[cfg(test)]
mod tests;
