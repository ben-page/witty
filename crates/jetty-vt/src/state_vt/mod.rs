//! The state writer: VT bytes that recreate a terminal's state in a fresh terminal built from the same `Config`.
//!
//! It reads [`State`] and writes only sequences the engine already parses; nothing here runs while bytes are fed.

mod cells;
#[cfg(test)]
pub(crate) mod observe;
mod rows;
#[cfg(test)]
mod tests;

use crate::grid::{ScreenKind, Style};
use crate::input::seq::{push_csi, push_decimal};
use crate::state::{Cursor, State};

/// Appends to `out` the bytes that recreate `state` in a fresh terminal built from the same configuration.
pub(crate) fn write(state: &State, out: &mut Vec<u8>) {
    let grid = &state.screens.get(ScreenKind::Primary).grid;
    let mut writer = rows::Writer {
        styles: &state.styles,
        links: &state.links,
        pen: Style::default(),
    };
    rows::write_rows(out, grid.history().iter().chain(grid.rows()), &mut writer);
    let cursor = state.screens.active().cursor;
    let pen = *state.styles.get(cursor.pen());
    cells::write_pen(out, &mut writer.pen, &pen, &state.links);
    write_position(cursor, out);
}

/// Moves the cursor to its row and column (`CUP`).
fn write_position(cursor: Cursor, out: &mut Vec<u8>) {
    push_csi(out);
    push_decimal(out, u32::from(cursor.row()) + 1);
    out.push(b';');
    push_decimal(out, u32::from(cursor.col()) + 1);
    out.push(b'H');
}
