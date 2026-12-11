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

use std::sync::Arc;

use super::cells::{write_char, write_pen};
use super::{write_cwd, write_osc};
use crate::grid::{Cell, CellKind, Color, Links, MarkKinds, Row, Style, StyleId, Styles};
use crate::input::seq::{push_csi, push_decimal};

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

/// The tables a row's cells are written through, and the pen the target holds.
pub(super) struct Writer<'a> {
    pub(super) styles: &'a Styles,
    pub(super) links: &'a Links,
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
    for (i, row) in rows.enumerate() {
        if i > 0 && entry == Entry::Fresh {
            writer.line_break(out);
        }
        entry = writer.write_row(out, row, entry);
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
    /// row: a row that wraps leaves a wrap pending, or its last column for the leading spacer.
    ///
    /// A row that does not wrap is written up to its last cell that is not [`Cell::BLANK`]; a row that wraps is
    /// written whole, so the target wraps where it did.
    fn write_row(&mut self, out: &mut Vec<u8>, row: &Row, entry: Entry) -> Entry {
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
        let dirty = self.enter(out, cells, entry);
        for (col, &cell) in cells[..end].iter().enumerate() {
            if cell.is_spacer() {
                continue;
            }
            self.write_cell(out, row, col, cell);
        }
        if dirty && !row.wraps() && end < cols {
            // The row opened under a colored pen: its blanks past the text take the default background.
            self.reset_rendition(out);
            push_csi(out);
            out.push(b'K');
        }
        self.write_marks(out, row);
        match (row.wraps(), cells.last()) {
            (true, Some(last)) if leading => Entry::Spacer(last.style()),
            (true, _) => Entry::Pending,
            (false, _) => Entry::Fresh,
        }
    }

    /// Prepares the row the stream wraps into and returns whether the target may hold blanks in a colored
    /// background past the row's text: a wrap on the target's last row scrolls, and the row it opens takes the pen's
    /// background.
    fn enter(&mut self, out: &mut Vec<u8>, cells: &[Cell], entry: Entry) -> bool {
        let first = cells.first().copied().unwrap_or(Cell::BLANK);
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
        for (kind, payload) in [
            (MarkKinds::PROMPT, b'P'),
            (MarkKinds::INPUT, b'B'),
            (MarkKinds::OUTPUT, b'C'),
        ] {
            if marks.contains(kind) {
                write_osc(out, b"133;", &[payload]);
            }
        }
        if marks.contains(MarkKinds::COMMAND_END) {
            write_command_end(out, row.exit_status());
        }
    }

    /// Writes the cell at `col`, then the tab that began there, then its zero-width characters.
    pub(super) fn write_cell(&mut self, out: &mut Vec<u8>, row: &Row, col: usize, cell: Cell) {
        let style = *self.style(cell.style());
        write_pen(out, &mut self.pen, &style, self.links);
        write_char(out, cell.ch());
        if cell.is_tab_start() && cell.kind() == CellKind::Narrow && col + 1 < row.len() {
            write_tab_start(out, col);
        }
        if cell.has_extras() {
            for mark in row.zero_width(col).chars() {
                write_char(out, mark);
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
    push_csi(out);
    push_decimal(out, u32::try_from(col + 2).unwrap_or(u32::MAX));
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
    out.extend_from_slice(b"\x1b\\");
}
