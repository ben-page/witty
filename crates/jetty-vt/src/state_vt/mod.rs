//! The state writer: VT bytes that recreate a terminal's state in a fresh terminal built from the same `Config`.
//!
//! It reads [`State`] and writes only sequences the engine already parses; nothing here runs while bytes are fed.

#[cfg(test)]
pub(crate) mod observe;
#[cfg(test)]
mod tests;

use crate::grid::{Cell, Row, ScreenKind};
use crate::input::seq::{push_csi, push_decimal};
use crate::state::{Cursor, State};

/// Appends to `out` the bytes that recreate `state` in a fresh terminal built from the same configuration.
pub(crate) fn write(state: &State, out: &mut Vec<u8>) {
    let rows = state.screens.get(ScreenKind::Primary).grid.rows();
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(b"\r\n");
        }
        write_text(row, out);
    }
    write_position(state.screens.active().cursor, out);
}

/// Writes the row's characters up to its last cell that is not a default blank; the halves of wide characters that
/// hold no text are skipped, as printing the character recreates them.
fn write_text(row: &Row, out: &mut Vec<u8>) {
    let cells = row.cells();
    let end = cells
        .iter()
        .rposition(|cell| *cell != Cell::BLANK)
        .map_or(0, |last| last + 1);
    let mut utf8 = [0; 4];
    for cell in cells[..end].iter().filter(|cell| !cell.is_spacer()) {
        out.extend_from_slice(cell.ch().encode_utf8(&mut utf8).as_bytes());
    }
}

/// Moves the cursor to its row and column (`CUP`).
fn write_position(cursor: Cursor, out: &mut Vec<u8>) {
    push_csi(out);
    push_decimal(out, u32::from(cursor.row()) + 1);
    out.push(b';');
    push_decimal(out, u32::from(cursor.col()) + 1);
    out.push(b'H');
}
