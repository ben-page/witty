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
use crate::state::{Cursor, State, TitleState};

/// Appends to `out` the bytes that recreate `state` in a fresh terminal built from the same configuration.
pub(crate) fn write(state: &State, out: &mut Vec<u8>) {
    let grid = &state.screens.get(ScreenKind::Primary).grid;
    let mut writer = rows::Writer {
        styles: &state.styles,
        links: &state.links,
        pen: Style::default(),
        cwd: None,
    };
    rows::write_rows(out, grid.history().iter().chain(grid.rows()), &mut writer);
    write_titles(&state.title, out);
    if writer.cwd.as_deref() != state.cwd.as_deref() {
        write_cwd(out, state.cwd.as_deref());
    }
    let cursor = state.screens.active().cursor;
    let pen = *state.styles.get(cursor.pen());
    cells::write_pen(out, &mut writer.pen, &pen, &state.links);
    write_position(cursor, out);
}

/// Writes the title stack, oldest entry first, each set and then pushed (`CSI 22 t`), then the current title and
/// icon name. A name is written only when it differs from what the target holds; an empty one resets it.
fn write_titles(titles: &TitleState, out: &mut Vec<u8>) {
    let saved = titles
        .stack()
        .map(|saved| (saved.title.as_deref(), saved.icon_name.as_deref(), true));
    let current = (titles.title(), titles.icon_name(), false);
    let (mut held_title, mut held_icon_name) = (None, None);
    for (title, icon_name, push) in saved.chain([current]) {
        if held_title != title {
            write_osc(out, b"2;", title.unwrap_or_default().as_bytes());
        }
        if held_icon_name != icon_name {
            write_osc(out, b"1;", icon_name.unwrap_or_default().as_bytes());
        }
        (held_title, held_icon_name) = (title, icon_name);
        if push {
            push_csi(out);
            out.extend_from_slice(b"22t");
        }
    }
}

/// Makes the target's working directory `cwd` (`OSC 7`); `None` writes an empty one, which forgets it.
fn write_cwd(out: &mut Vec<u8>, cwd: Option<&[u8]>) {
    write_osc(out, b"7;", cwd.unwrap_or_default());
}

/// Writes `OSC head payload ST`.
fn write_osc(out: &mut Vec<u8>, head: &[u8], payload: &[u8]) {
    out.extend_from_slice(b"\x1b]");
    out.extend_from_slice(head);
    out.extend_from_slice(payload);
    out.extend_from_slice(b"\x1b\\");
}

/// Moves the cursor to its row and column (`CUP`).
fn write_position(cursor: Cursor, out: &mut Vec<u8>) {
    push_csi(out);
    push_decimal(out, u32::from(cursor.row()) + 1);
    out.push(b';');
    push_decimal(out, u32::from(cursor.col()) + 1);
    out.push(b'H');
}
