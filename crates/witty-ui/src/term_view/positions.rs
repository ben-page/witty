//! The pure position helpers: a position names a cell as its logical line and the cells from that line's
//! start, and a viewport row names the position of its first cell. A child of [`term_view`](super), which
//! holds the screen copy that uses them (re-exported there).

use witty_protocol::{Pos, PosRange};
use witty_render::SelRange;

use crate::cell::Cell;
use crate::selection::Selection;

// Positions and viewport cells. A position names a cell as its logical line
// and the cells from that line's start; a viewport row names the position of
// its first cell. Going from a position to a cell is `cell_of` alone, so
// select mode's cursor, the selection and search highlights all show a
// position in the same cell.

/// The position of the cell `col` cells after the row start `start`.
#[must_use]
pub fn cell_pos(start: Pos, col: u16) -> Pos {
    Pos::new(
        start.screen,
        start.line,
        start.offset.saturating_add(u32::from(col)),
    )
}

/// The position of viewport cell `cell` in a viewport `cols` wide whose
/// rows start at `row_starts`: its row's start plus the column. `None`
/// outside the viewport.
#[must_use]
pub fn pos_at(row_starts: &[Pos], cols: u16, cell: Cell) -> Option<Pos> {
    if cell.col >= cols {
        return None;
    }
    Some(cell_pos(*row_starts.get(usize::from(cell.row))?, cell.col))
}

/// What an update says of the lines past the ends of the rows it shows.
#[derive(Clone, Copy, Debug)]
pub(super) struct LiveLines {
    /// The view shows the live screen before and after: no text is below its last row.
    pub(super) at_bottom: bool,
    /// No row entered history: a line that was on screen is not above its first row.
    pub(super) history_same: bool,
}

/// Whether a line of `range` that rows starting at `old` showed is gone from the terminal, now that they
/// start at `new`, or one that was not there opened inside it. A line keeps its number while it is held, and
/// numbers rise down the screen, so a line missing between two rows is gone.
pub(super) fn lines_changed(range: PosRange, old: &[Pos], new: &[Pos], live: LiveLines) -> bool {
    let missing = |from: &[Pos], line: u64| from.binary_search_by_key(&line, |s| s.line).is_err();
    let ends = |starts: &[Pos]| Some((starts.first()?.line, starts.last()?.line));
    let (Some((old_first, old_last)), Some((first, last))) = (ends(old), ends(new)) else {
        return false;
    };
    let gone = |line: u64| {
        let not_above = first < line || (live.at_bottom && live.history_same);
        let not_below = line < last || live.at_bottom;
        not_above && not_below && missing(new, line)
    };
    let opened = |line: u64| old_first < line && line < old_last && missing(old, line);
    let (from, to) = (range.start.line, range.end.line);
    let inside = |s: &&Pos| (from..=to).contains(&s.line);
    old.iter().filter(inside).any(|s| gone(s.line))
        || new.iter().filter(inside).any(|s| opened(s.line))
}

/// The viewport cell showing `pos`, in a viewport `cols` wide
/// whose rows start at `row_starts`; `None` when it is not on screen.
///
/// **Past the end.** A position past its line's last row (a resize
/// narrowed the line, or a line selection's end) shows at that row's last
/// cell, where the server's `locate` puts it, so a copy reads from the cell
/// shown. On the viewport's last row it is not shown: the line may go on
/// below.
#[must_use]
pub fn cell_of(pos: Pos, row_starts: &[Pos], cols: u16) -> Option<Cell> {
    if cols == 0 {
        return None;
    }
    let row = row_starts
        .iter()
        .rposition(|s| s.screen == pos.screen && s.line == pos.line && s.offset <= pos.offset)?;
    let into = pos.offset - row_starts.get(row)?.offset;
    let col = match u16::try_from(into) {
        Ok(c) if c < cols => c,
        _ if row + 1 < row_starts.len() => cols - 1,
        _ => return None,
    };
    Some(Cell {
        row: u16::try_from(row).ok()?,
        col,
    })
}

/// The part of `range` visible in a viewport of `cols` columns whose rows
/// start at `row_starts`, in viewport cells; `None` if nothing of it is
/// visible. A one-cell range is one cell (unlike an empty selection). Each
/// end on screen is the cell [`cell_of`] shows it in; an end above the
/// viewport starts at its first overlapping row's first cell, one below ends
/// at its last overlapping row's last cell.
#[must_use]
pub fn range_cells(range: PosRange, row_starts: &[Pos], cols: u16) -> Option<SelRange> {
    if cols == 0 {
        return None;
    }
    let last_col = cols - 1;
    let overlaps = |start: &Pos| cell_pos(*start, last_col) >= range.start && *start <= range.end;
    let index = |row: usize| u16::try_from(row).ok();
    let start = match cell_of(range.start, row_starts, cols) {
        Some(cell) => cell,
        None => Cell {
            row: index(row_starts.iter().position(overlaps)?)?,
            col: 0,
        },
    };
    let end = match cell_of(range.end, row_starts, cols) {
        Some(cell) => cell,
        None => Cell {
            row: index(row_starts.iter().rposition(overlaps)?)?,
            col: last_col,
        },
    };
    // The renderer's range is `(row, col)` pairs.
    Some(SelRange {
        start: (start.row, start.col),
        end: (end.row, end.col),
        block: false,
    })
}

/// The part of `sel` visible in a viewport of `cols` columns whose rows start
/// at `row_starts`, in viewport cells; `None` if nothing of it is visible or
/// it is empty. A block keeps each corner's column, also for a corner
/// scrolled out of view: its offset into its line, modulo `cols` (rows of a
/// wrapped line are `cols` cells each, except where a wide character wrapped
/// early).
#[must_use]
pub fn sel_range(sel: &Selection, row_starts: &[Pos], cols: u16) -> Option<SelRange> {
    if sel.is_empty() {
        return None;
    }
    let range = sel.range();
    let mut cells = range_cells(range, row_starts, cols)?;
    if sel.is_block() {
        let column = |pos: Pos| {
            cell_of(pos, row_starts, cols).map_or_else(
                || u16::try_from(pos.offset % u32::from(cols)).unwrap_or(0),
                |c| c.col,
            )
        };
        cells.start.1 = column(range.start);
        cells.end.1 = column(range.end);
        cells.block = true;
    }
    Some(cells)
}
