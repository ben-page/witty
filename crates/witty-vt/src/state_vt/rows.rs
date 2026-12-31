//! Rows: history rows, then grid rows, written top to bottom as one stream from the top-left cell of a fresh screen.
//!
//! The target's own scrolling pushes the rows that leave its screen into history, so the stream never erases the
//! screen (`ED 2` would push it into history). A row that does not wrap ends with CRLF; a row that wraps ends with
//! nothing, and the next row's first character makes the target wrap, as autowrap made the source wrap. A wide
//! character that did not fit in a row's last column is printed there, so the target leaves the same leading spacer.
//!
//! A row's shell marks are written after its text, while the target's cursor is still on the row (on a row the
//! stream wraps into, it is not there until the row's first character prints), each stamped with the row's folder
//! (`OSC 7` first when that differs from the target's). A prompt is marked with `OSC 133 P`, not `A`: `A` starts a
//! fresh line, which would split the row or break the wrap into it.
//!
//! No tab starts in a row's last column (it would move nowhere); ICH or a shrink moves one there. So the target makes
//! it one cell to the left and moves it there with ICH ([`Shift`]): at once on a row that does not wrap, and on a row
//! that wraps after the next row's first character makes the wrap, from that row, as ICH clears a pending wrap.

use std::sync::Arc;

use super::cells::{write_char, write_pen};
use super::{write_cwd, write_osc};
use crate::encode::{push_csi, push_decimal};
use crate::grid::{Cell, CellKind, Color, Links, MarkKinds, Row, Style, StyleId, Styles};

/// A wide character the target prints where a wrapping row's leading spacer must be made but the next row does not
/// begin with a wide character in a matching pen; the next row overwrites it.
const PLACEHOLDER: char = '中';

/// How the target's cursor stands when a row starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    /// At column 0 of a row the stream has not written: the first row, or the row after a line break.
    Fresh,
    /// A wrap is pending in the previous row's last column: the next character printed wraps.
    Pending,
    /// In the previous row's last column, which must become a leading spacer in this style: printing a wide
    /// character there leaves one and wraps.
    Spacer(StyleId),
}

/// A tab start in a row's last column, which no tab makes: it is made in `col`, the column of the cell before the
/// last, then ICH moves it `width` columns right, into the last column, and the cell that belongs in `col`, `width`
/// wide, is written there.
#[derive(Clone, Copy, Debug)]
struct Shift {
    col: usize,
    width: usize,
}

impl Shift {
    /// The shift of `row`'s last-column tab start, if it has one the target can make on a screen `screen_rows`
    /// high: a row that wraps is shifted from the next row, which on a one-row screen has scrolled it away.
    fn of(row: &Row, screen_rows: u16) -> Option<Self> {
        let cells = row.cells();
        let last = cells.len().checked_sub(1).filter(|&last| last > 0)?;
        let tab = cells[last];
        if !tab.is_tab_start() || tab.kind() != CellKind::Narrow || (row.wraps() && screen_rows < 2)
        {
            return None;
        }
        let width = if cells[last - 1].kind() == CellKind::Spacer {
            2
        } else {
            1
        };
        Some(Self {
            col: last - width,
            width,
        })
    }
}

/// Where the target's cursor goes back to after shifting the row above: a column, or the cell written last when it
/// left a wrap pending, written again.
#[derive(Clone, Copy)]
enum Back {
    Column(usize),
    Reprint(usize),
}

/// The tables a row's cells are written through, and the pen the target holds.
pub(super) struct Writer<'a> {
    pub(super) styles: &'a Styles,
    pub(super) links: &'a Links,
    /// The height of the target's screens.
    pub(super) screen_rows: u16,
    /// The target's pen.
    pub(super) pen: Style,
    /// The target's working directory: the last `OSC 7` written.
    pub(super) cwd: Option<Arc<[u8]>>,
}

/// Writes `rows`, top first, as one stream from the top-left cell of a fresh screen.
pub(super) fn write_rows<'r>(
    out: &mut Vec<u8>,
    rows: impl Iterator<Item = &'r Row>,
    writer: &mut Writer<'_>,
) {
    let mut entry = Entry::Fresh;
    let mut owed = None;
    for (i, row) in rows.enumerate() {
        if i > 0 && entry == Entry::Fresh {
            writer.line_break(out);
        }
        (entry, owed) = writer.write_row(out, row, entry, owed);
    }
    // The last row wraps into none: its shift is made on it, where the cursor is.
    if let Some((row, shift)) = owed {
        writer.shift(out, row, shift);
    }
}

impl Writer<'_> {
    fn style(&self, id: StyleId) -> &Style {
        self.styles.get(id)
    }

    /// Ends a row that does not wrap. The pen's background is made the default first: a line feed on the last row
    /// scrolls, and the row it opens takes the pen's background.
    fn line_break(&mut self, out: &mut Vec<u8>) {
        if self.pen.bg != Color::Default {
            self.reset_rendition(out);
        }
        out.extend_from_slice(b"\r\n");
    }

    /// Makes the pen's rendition the default, keeping its link.
    fn reset_rendition(&mut self, out: &mut Vec<u8>) {
        let reset = Style {
            link: self.pen.link,
            ..Style::default()
        };
        write_pen(out, &mut self.pen, &reset, self.links);
    }

    /// Writes `row`'s cells, the target's cursor standing as `entry` says, and returns how it stands for the next
    /// row: a row that wraps leaves a wrap pending, or its last column for the leading spacer. `owed` is the row
    /// above's shift, made once this row's first character has made the wrap into it; the returned one is this
    /// row's, owed by the next row.
    ///
    /// A row that does not wrap is written up to its last cell that is not [`Cell::BLANK`]; a row that wraps is
    /// written whole, so the target wraps where it did.
    fn write_row<'r>(
        &mut self,
        out: &mut Vec<u8>,
        row: &'r Row,
        entry: Entry,
        mut owed: Option<(&Row, Shift)>,
    ) -> (Entry, Option<(&'r Row, Shift)>) {
        let cells = row.cells();
        let cols = cells.len();
        let leading = row.wraps()
            && cells
                .last()
                .is_some_and(|cell| cell.kind() == CellKind::LeadingSpacer);
        let mut end = match (row.wraps(), leading) {
            (true, true) => cols - 1,
            (true, false) => cols,
            (false, _) => cells
                .iter()
                .rposition(|cell| *cell != Cell::BLANK)
                .map_or(0, |last| last + 1),
        };
        // The row the stream wraps into: something must print to make the wrap.
        if entry != Entry::Fresh {
            end = end.max(1).min(cols);
        }
        let shift = Shift::of(row, self.screen_rows);
        // The first character printed: the last column's tab start when it is made in column 0.
        let first = match shift {
            Some(Shift { col: 0, .. }) => cells[cols - 1],
            _ => cells[0],
        };
        let dirty = self.enter(out, first, entry);
        for (col, &cell) in cells[..shift.map_or(end, |shift| shift.col)]
            .iter()
            .enumerate()
        {
            if cell.is_spacer() {
                continue;
            }
            self.write_cell(out, row, col, cell);
            let width = if cell.kind() == CellKind::Wide { 2 } else { 1 };
            let back = if col + width == cols {
                Back::Reprint(col)
            } else {
                Back::Column(col + width)
            };
            self.pay(out, &mut owed, row, back);
        }
        let mut next = None;
        if let Some(shift) = shift {
            let last = cols - 1;
            self.write_cell_at(out, row, last, shift.col, cells[last]);
            self.pay(out, &mut owed, row, Back::Column(shift.col + 1));
            if row.wraps() {
                // A placeholder in the last column makes the wrap pending; the shift pushes it off the row.
                write_column(out, last);
                write_char(out, ' ');
                next = Some((row, shift));
            } else {
                self.shift(out, row, shift);
            }
        }
        debug_assert!(
            owed.is_none(),
            "a row that wraps into another is written whole"
        );
        if dirty && !row.wraps() && end < cols {
            // The row opened under a colored pen: its blanks past the text take the default background.
            self.reset_rendition(out);
            push_csi(out);
            out.push(b'K');
        }
        if row.is_elsewhere() {
            write_osc(out, b"633;P;", b"WittyElsewhere=1");
        }
        self.write_marks(out, row);
        // After the marks: a prompt mark clears it.
        if row.is_failed() {
            let value = if row.starts_failed() { b'1' } else { b'2' };
            write_osc(out, b"633;P;WittyFailed=", &[value]);
        }
        let entry = match (row.wraps(), cells.last()) {
            (true, Some(last)) if leading => Entry::Spacer(last.style()),
            (true, _) => Entry::Pending,
            (false, _) => Entry::Fresh,
        };
        (entry, next)
    }

    /// Makes the shift `owed` by the row above, if any, from the cursor's row, then puts the cursor back as `back`
    /// says.
    fn pay(&mut self, out: &mut Vec<u8>, owed: &mut Option<(&Row, Shift)>, row: &Row, back: Back) {
        let Some((above, shift)) = owed.take() else {
            return;
        };
        push_csi(out);
        out.push(b'A');
        self.shift(out, above, shift);
        push_csi(out);
        out.push(b'B');
        match back {
            Back::Column(col) => write_column(out, col),
            Back::Reprint(col) => {
                write_column(out, col);
                self.write_cell(out, row, col, row.cells()[col]);
            }
        }
    }

    /// Moves the tab start made in `shift.col` of the cursor's row into the last column (ICH), then writes the cell
    /// of `row` that belongs in `shift.col`.
    fn shift(&mut self, out: &mut Vec<u8>, row: &Row, shift: Shift) {
        write_column(out, shift.col);
        push_csi(out);
        push_decimal(out, u32::try_from(shift.width).unwrap_or(u32::MAX));
        out.push(b'@');
        self.write_cell(out, row, shift.col, row.cells()[shift.col]);
    }

    /// Prepares the row the stream wraps into, whose first character printed is `first`, and returns whether the
    /// target may hold blanks in a colored background past the row's text: a wrap on the target's last row scrolls,
    /// and the row it opens takes the pen's background.
    fn enter(&mut self, out: &mut Vec<u8>, first: Cell, entry: Entry) -> bool {
        let first_bg = self.style(first.style()).bg;
        match entry {
            Entry::Fresh => false,
            Entry::Pending => first_bg != Color::Default,
            Entry::Spacer(spacer) => {
                // A leading spacer takes the background of the pen that printed the wide character.
                let spacer = *self.style(spacer);
                let erase = spacer.erase();
                let matches = first.kind() == CellKind::Wide && first_bg == spacer.bg;
                if !matches {
                    write_pen(out, &mut self.pen, &erase, self.links);
                    write_char(out, PLACEHOLDER);
                    out.push(b'\r');
                }
                !matches || spacer.bg != Color::Default
            }
        }
    }

    /// Writes `row`'s shell marks, the target's cursor on the row, after making the target's folder the row's stamp:
    /// every mark stamps its row with the folder the terminal holds.
    fn write_marks(&mut self, out: &mut Vec<u8>, row: &Row) {
        let marks = row.marks();
        if marks.is_empty() {
            return;
        }
        if self.cwd.as_deref() != row.cwd().map(|cwd| &**cwd) {
            self.cwd = row.cwd().cloned();
            write_cwd(out, self.cwd.as_deref());
        }
        // A row can hold the end of one command and the prompt of the next: in the order the shell wrote them.
        if marks.contains(MarkKinds::COMMAND_END) {
            write_command_end(out, row.exit_status());
        }
        for (kind, payload) in [
            (MarkKinds::OUTPUT, b'C'),
            (MarkKinds::PROMPT, b'P'),
            (MarkKinds::INPUT, b'B'),
        ] {
            if marks.contains(kind) {
                write_osc(out, b"133;", &[payload]);
            }
        }
    }

    /// Writes the cell at `col`, then the tab that began there, then its zero-width characters.
    pub(super) fn write_cell(&mut self, out: &mut Vec<u8>, row: &Row, col: usize, cell: Cell) {
        self.write_cell_at(out, row, col, col, cell);
    }

    /// Writes `cell`, the cell of `row` at `col`, in column `at` of the cursor's row: the cell, the tab that began
    /// there, then its zero-width characters.
    fn write_cell_at(&mut self, out: &mut Vec<u8>, row: &Row, col: usize, at: usize, cell: Cell) {
        let style = *self.style(cell.style());
        write_pen(out, &mut self.pen, &style, self.links);
        write_char(out, cell.ch());
        if cell.is_tab_start() && cell.kind() == CellKind::Narrow && at + 1 < row.len() {
            write_tab_start(out, at);
        }
        if cell.has_extras() {
            // A cluster can outlive mode 2027. Replay only the tail with
            // clustering enabled, keeping adjacent legacy glyphs separate.
            let marks = row.zero_width(col);
            let clustered = marks
                .chars()
                .any(|ch| crate::width::width(ch) != Some(crate::width::Width::Zero))
                || (cell.kind() == CellKind::Wide)
                    != (crate::width::width(cell.ch()) == Some(crate::width::Width::Wide));
            if clustered {
                out.extend_from_slice(b"\x1b[?2027h");
            }
            for mark in marks.chars() {
                write_char(out, mark);
            }
            if clustered {
                out.extend_from_slice(b"\x1b[?2027l");
            }
        }
    }
}

/// Marks the blank just written at `col` as where a tab began: back onto it, a tab (which crosses only blanks, as
/// the cells to its right are not written yet, and marks it), then to the next column. A write would clear the mark,
/// so the cell is written before the tab, never after. The target's stops are the defaults while rows are written.
fn write_tab_start(out: &mut Vec<u8>, col: usize) {
    push_csi(out);
    out.push(b'D');
    out.push(b'\t');
    write_column(out, col + 1);
}

/// Moves the cursor to column `col` of its row (`CHA`).
fn write_column(out: &mut Vec<u8>, col: usize) {
    push_csi(out);
    push_decimal(out, u32::try_from(col + 1).unwrap_or(u32::MAX));
    out.push(b'G');
}

/// Writes a command-end mark (`OSC 133 ; D`) with its exit status, if it has one.
fn write_command_end(out: &mut Vec<u8>, status: Option<i32>) {
    out.extend_from_slice(b"\x1b]133;D");
    if let Some(status) = status {
        out.push(b';');
        if status < 0 {
            out.push(b'-');
        }
        push_decimal(out, status.unsigned_abs());
    }
    // The failed rows are written one by one, so this end must not mark any.
    out.extend_from_slice(b";WittyRow=1\x1b\\");
}
