//! Whether an update of a new size leaves a range's text as it was. Rows cannot be compared one to
//! one then, as a reflow splits lines elsewhere, but a position names the same text at any width: so
//! the cells are compared by position. A child of [`term_view`](super), so it reads the decode
//! buffer and the preedit overlay's saved cells.

use std::mem;

use witty_protocol::{DecodedCell, Pos, PosRange, ScreenView, TermUpdate, decode_row};

use super::{TermView, cell_pos, continues, range_cells};
use crate::cell::Cell;

/// The viewport cell that holds `pos`, in a viewport `cols` wide whose rows start at `starts`; `None`
/// when none does. Unlike [`cell_of`](super::cell_of), never a cell standing in for a position past
/// its line's end.
fn holding(pos: Pos, starts: &[Pos], cols: u16) -> Option<Cell> {
    let row = starts
        .iter()
        .rposition(|s| s.screen == pos.screen && s.line == pos.line && s.offset <= pos.offset)?;
    let col = u16::try_from(pos.offset - starts.get(row)?.offset).ok()?;
    (col < cols).then_some(Cell {
        row: u16::try_from(row).ok()?,
        col,
    })
}

/// The positions of row `row`'s cells and their columns. A trailing leading spacer (a wide character
/// wrapped early) is left out: no offset counts it, so its position is the next row's first cell.
fn positions(starts: &[Pos], cols: u16, row: usize) -> impl Iterator<Item = (Pos, usize)> + '_ {
    let next = starts.get(row + 1).copied();
    starts
        .get(row)
        .into_iter()
        .flat_map(move |&start| (0..cols).map(move |c| (cell_pos(start, c), usize::from(c))))
        .take_while(move |(pos, _)| {
            next.is_none_or(|n| n.screen != pos.screen || n.line != pos.line || *pos < n)
        })
}

/// Whether `pos`, which no cell of a viewport whose rows start at `starts` holds, was cut off rather
/// than scrolled out of view. The alternate screen has nothing outside the viewport; on the primary
/// one, the end of the position's line must be in view.
fn cut_off(pos: Pos, starts: &[Pos]) -> bool {
    pos.screen == ScreenView::Alternate
        || (starts
            .iter()
            .any(|s| s.line == pos.line && s.offset <= pos.offset)
            && starts.last().is_some_and(|s| s.line > pos.line))
}

/// A cell's text; a blank cell and a wide character's second cell both read as empty.
fn text_of(cell: &DecodedCell) -> &str {
    cell.text.trim_matches(' ')
}

impl TermView {
    /// Whether the cells of `range` on screen read the same once update `u` is applied, which brings
    /// a new size (`self` still holds the state before it). Lost when a
    /// cell shown before and after has other text, or when one that held text was cut off. A cell in
    /// view only before or only after is not compared.
    ///
    /// A method because it reuses the decode buffer.
    pub(super) fn text_survives_resize(&mut self, range: PosRange, u: &TermUpdate) -> bool {
        let mut scratch = mem::take(&mut self.scratch);
        let starts = u.row_starts.as_deref().unwrap_or(&self.row_starts);
        let same = u.changed.iter().all(|r| {
            let row = usize::from(r.index);
            let covered = |pos: Pos| range.start <= pos && pos <= range.end;
            if !positions(starts, u.cols, row).any(|(pos, _)| covered(pos)) {
                return true;
            }
            decode_row(r, u.cols, &mut scratch);
            positions(starts, u.cols, row)
                .filter(|&(pos, _)| covered(pos))
                .all(
                    |(pos, col)| match (self.program_cell(pos), scratch.get(col)) {
                        (Some(old), Some(new)) => text_of(old) == text_of(new),
                        _ => true,
                    },
                )
        });
        let survives = same && !self.text_cut_off(range, starts, u.cols);
        self.scratch = scratch;
        survives
    }

    /// Whether a cell of `range` that holds text now is cut off in a viewport `cols` wide whose rows
    /// start at `starts`.
    fn text_cut_off(&self, range: PosRange, starts: &[Pos], cols: u16) -> bool {
        (0..self.row_starts.len())
            .flat_map(|row| positions(&self.row_starts, self.grid.cols(), row))
            .filter(|&(pos, _)| range.start <= pos && pos <= range.end)
            .any(|(pos, _)| {
                holding(pos, starts, cols).is_none()
                    && cut_off(pos, starts)
                    && self
                        .program_cell(pos)
                        .is_some_and(|c| !text_of(c).is_empty())
            })
    }

    /// The program's cell at `pos`: under a preedit overlay the real (saved) one. `None` out of view.
    fn program_cell(&self, pos: Pos) -> Option<&DecodedCell> {
        let cols = self.grid.cols();
        let cell = holding(pos, &self.row_starts, cols)?;
        let (row, col) = (usize::from(cell.row), usize::from(cell.col));
        self.overlay
            .under(row, col)
            .or_else(|| self.grid.cells().get(row * usize::from(cols) + col))
    }

    /// Whether a block selection over `range` keeps its rectangle in update `u`. A new width moves
    /// the columns of soft-wrapped rows, so it keeps it only if no row of the block in view goes on
    /// from the one above, before or after.
    pub(super) fn block_survives(&self, range: PosRange, u: &TermUpdate) -> bool {
        let wrapped = |starts: &[Pos], cols: u16| {
            range_cells(range, starts, cols)
                .is_some_and(|c| (c.start.0..=c.end.0).any(|row| continues(starts, row)))
        };
        u.cols == self.grid.cols()
            || !(wrapped(&self.row_starts, self.grid.cols())
                || wrapped(u.row_starts.as_deref().unwrap_or(&self.row_starts), u.cols))
    }
}

#[cfg(test)]
mod tests;
