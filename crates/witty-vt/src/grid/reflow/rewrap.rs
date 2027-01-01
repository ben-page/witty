//! Re-splitting logical lines into rows of a new width.

use std::sync::Arc;

use super::super::position::LineOffset;
use super::super::{Cell, CellKind, CommandRow, MarkKinds, Row, Styles};

/// Rows of the new width, each with its start in its line set.
pub(super) struct Rewrapped {
    pub(super) rows: Vec<Row>,
    /// Consumed rows whose buffers are free for the caller to reuse.
    pub(super) spare: Vec<Row>,
}

/// The shell metadata of an input row that has not yet reached an output row.
struct Metadata {
    marks: MarkKinds,
    command: CommandRow,
    exit_status: Option<i32>,
    cwd: Option<Arc<[u8]>>,
}

/// Rewraps rows fed in order, reusing the buffers of rows it has consumed before allocating new ones. A row that is a
/// whole line and fits the new width ([`fits_unchanged`]) is moved as it is, since rewrapping it would rewrite the same
/// cells.
pub(super) struct Rewrapper<'s> {
    /// Where a leading spacer's style is interned.
    styles: &'s mut Styles,
    cols: usize,
    /// Whether a row that fits unchanged is moved instead of rewritten; off only for the full rewrap tests compare with.
    move_fitting: bool,
    rows: Vec<Row>,
    spare: Vec<Row>,
    /// Cells written into the last output row.
    fill: usize,
    /// Whether the last input row wrapped, so the next one continues its line.
    continuing: bool,
    /// Unlike marks, this flag follows every part of the input row.
    elsewhere: bool,
    /// Follows every part of the input row too, but `FIRST` only its start.
    command: CommandRow,
    pending: Option<Metadata>,
}

impl<'s> Rewrapper<'s> {
    /// A rewrapper emitting rows `cols` wide, interning in `styles` the style of the leading spacers it makes. `cols`
    /// must be at least 1. A line starts where its first row did.
    pub(super) fn new(cols: u16, styles: &'s mut Styles) -> Self {
        Self {
            styles,
            cols: usize::from(cols),
            move_fitting: true,
            rows: Vec::new(),
            spare: Vec::new(),
            fill: 0,
            continuing: false,
            elsewhere: false,
            command: CommandRow::empty(),
            pending: None,
        }
    }

    /// A rewrapper that rewrites every row, the reflow as it was before rows that fit were moved: the oracle a moving
    /// reflow is compared with.
    #[cfg(test)]
    pub(super) fn rewrapping_all(cols: u16, styles: &'s mut Styles) -> Self {
        Self {
            move_fitting: false,
            ..Self::new(cols, styles)
        }
    }

    /// Offers a row whose cells are not input, to be reused as output.
    pub(super) fn recycle(&mut self, row: Row) {
        self.spare.push(row);
    }

    /// Consumes the next input row.
    pub(super) fn push(&mut self, row: Row) {
        if !self.continuing
            && self.move_fitting
            && let Some(fit) = fits_unchanged(&row, self.cols)
        {
            self.place(row, fit);
            return;
        }
        self.elsewhere = row.is_elsewhere();
        self.command = row.command().difference(CommandRow::FIRST);
        if !self.continuing {
            self.open_row(row.start());
        }
        self.continuing = row.wraps();
        self.pending = Some(Metadata {
            marks: row.marks(),
            command: row.command(),
            exit_status: row.exit_status(),
            cwd: row.cwd().cloned(),
        });
        self.copy_content(&row);
        self.apply_metadata();
        self.spare.push(row);
    }

    pub(super) fn finish(self) -> Rewrapped {
        Rewrapped {
            rows: self.rows,
            spare: self.spare,
        }
    }

    /// Writes the cells a row adds to its line ([`Row::reflow_len`]).
    fn copy_content(&mut self, row: &Row) {
        let cells = row.cells();
        let end = row.reflow_len();
        for (col, &cell) in cells[..end].iter().enumerate() {
            match cell.kind() {
                CellKind::Narrow => self.put(cell, row.zero_width(col)),
                CellKind::Wide => self.put_wide(cell, row.zero_width(col)),
                CellKind::Spacer | CellKind::LeadingSpacer => {}
            }
        }
    }

    #[inline]
    fn put(&mut self, cell: Cell, marks: &str) {
        if self.fill == self.cols {
            self.wrap();
        }
        self.apply_metadata();
        self.write(cell, marks);
    }

    /// A wide character that would start in the last column leaves a leading spacer there, in the style print
    /// gives it ([`Style::erase`](super::super::Style::erase) of the character's style), and moves to the next
    /// row. In one column it cannot fit at all, so it becomes two blanks in its style (its marks are dropped), which
    /// keeps every later offset of the line where it was.
    fn put_wide(&mut self, cell: Cell, marks: &str) {
        if self.cols == 1 {
            let blank = Cell::new(' ', cell.style());
            self.put(blank, "");
            self.put(blank, "");
            return;
        }
        if self.fill == self.cols {
            self.wrap();
        } else if self.fill + 1 == self.cols {
            let erase = self.styles.get(cell.style()).erase();
            let erase = self.styles.intern(&erase);
            self.write(Cell::new(' ', erase).with_kind(CellKind::LeadingSpacer), "");
            self.wrap();
        }
        self.apply_metadata();
        self.write(cell, marks);
        self.write(Cell::new(' ', cell.style()).with_kind(CellKind::Spacer), "");
    }

    #[inline]
    fn write(&mut self, cell: Cell, marks: &str) {
        let col = self.fill;
        if let Some(row) = self.rows.last_mut() {
            row.put(col, cell);
        }
        if !marks.is_empty() {
            self.write_marks(col, marks);
        }
        self.fill += 1;
    }

    /// Attaches `marks` to the cell just written at `col`; few cells have any.
    #[inline(never)]
    fn write_marks(&mut self, col: usize, marks: &str) {
        if let Some(row) = self.rows.last_mut() {
            for mark in marks.chars() {
                row.push_zero_width(col, mark);
            }
        }
    }

    /// Gives the pending metadata to the last output row. Asked for each cell, and there is some for the first of a row.
    #[inline]
    fn apply_metadata(&mut self) {
        if self.pending.is_some()
            && let Some(pending) = self.pending.take()
        {
            self.give_metadata(pending);
        }
    }

    /// Gives `pending` to the last output row: marks union, a later exit status wins.
    #[inline(never)]
    fn give_metadata(&mut self, pending: Metadata) {
        let Some(row) = self.rows.last_mut() else {
            return;
        };
        row.record_origin(self.elsewhere);
        row.set_marks(row.marks() | pending.marks);
        row.set_command(row.command() | pending.command);
        if pending.exit_status.is_some() {
            row.set_exit_status(pending.exit_status);
        }
        // Latest wins: a later mark replaces the folder even with none.
        if !pending.marks.is_empty() {
            row.set_cwd(pending.cwd);
        }
    }

    /// Ends the last output row as one that continues on the next.
    fn wrap(&mut self) {
        if let Some(row) = self.rows.last_mut() {
            row.set_wraps(true);
            let next = row.start().after(row);
            self.open_row(next);
        }
    }

    fn open_row(&mut self, start: LineOffset) {
        let mut row = take_row(&mut self.spare, self.cols);
        row.set_start(start);
        row.set_elsewhere(self.elsewhere);
        row.set_command(self.command);
        self.rows.push(row);
        self.fill = 0;
    }

    /// Moves in a row that [`fits_unchanged`] as the next output row, made `cols` wide. The cells a rewrap writes go
    /// through [`Row::put`], which clears a tab-start bit, so the row's bits are cleared too. The next row opens a
    /// new one, as a row that does not wrap leaves nothing to continue, so `fill` is not read before it is reset.
    fn place(&mut self, mut row: Row, fit: Fit) {
        row.resize(self.cols, Cell::BLANK);
        if fit.tab_starts {
            row.clear_tab_starts();
        }
        self.rows.push(row);
        self.continuing = false;
    }
}

/// A row that [`fits_unchanged`].
#[derive(Clone, Copy)]
struct Fit {
    /// Whether a cell has its tab-start bit, which a rewrap would clear.
    tab_starts: bool,
}

/// Whether rewrapping `row` alone, as a whole line, into rows `cols` wide gives one row holding its cells (less their
/// tab-start bits): it does not wrap, nothing at or past `cols` is text ([`Row::reflow_len`]), and every wide
/// character is a head and the spacer [`Rewrapper::put_wide`] writes for it. A row without its line's start (the
/// oldest held row, after eviction) counts as a whole line: a rewrap starts there too. A blank with a zero-width mark
/// is a narrow cell like any other; the row keeps its marks (the cell bit says whether it has any, as `Row` keeps
/// them in step), its shell marks, its exit status and its folder, as the rewrap's single output row would.
fn fits_unchanged(row: &Row, cols: usize) -> Option<Fit> {
    if row.wraps() {
        return None;
    }
    let cells = row.cells();
    let (kept, cut) = cells.split_at(cols.min(cells.len()));
    // Folds, not early exits, so that both scans vectorize: most rows pass them, and each cell is read once.
    let text_cut = cut
        .iter()
        .fold(0, |bits, cell| bits | cell.difference(Cell::BLANK));
    let (kinds, tab_starts) = kept.iter().fold((0, false), |(kinds, tabs), cell| {
        (kinds | cell.kind_bits(), tabs | cell.is_tab_start())
    });
    (text_cut == 0 && (kinds == 0 || pairs_as_written(kept))).then_some(Fit { tab_starts })
}

/// Whether every wide character in `cells` is followed by the spacer [`Rewrapper::put_wide`] writes for it (a blank
/// spacer in its style, with no zero-width marks; a tab-start bit is cleared anyway), and no other spacer is there.
fn pairs_as_written(cells: &[Cell]) -> bool {
    let mut cells = cells.iter();
    while let Some(&cell) = cells.next() {
        match cell.kind() {
            CellKind::Narrow => {}
            CellKind::Wide => {
                let written = Cell::new(' ', cell.style()).with_kind(CellKind::Spacer);
                if cells.next().map(|spacer| spacer.with_tab_start(false)) != Some(written) {
                    return false;
                }
            }
            CellKind::Spacer | CellKind::LeadingSpacer => return false,
        }
    }
    true
}

/// A blank row of `width` cells, reusing a buffer from `spare` when there is one.
pub(super) fn take_row(spare: &mut Vec<Row>, width: usize) -> Row {
    match spare.pop() {
        Some(mut row) => {
            row.reset(width, Cell::BLANK);
            row
        }
        None => Row::new(width, Cell::BLANK),
    }
}
