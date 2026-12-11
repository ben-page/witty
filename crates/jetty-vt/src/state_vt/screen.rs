//! The cursor and what goes with it: a screen's saved cursor and kitty stack, the tab stops, the margins, the
//! character sets, and the cursor's place with its pending wrap.
//!
//! No sequence makes a wrap pending; printing does. So a pending wrap is recreated by printing again the cell it is
//! pending on, as the cell already is: the cell does not change and the wrap is pending after it.

use super::modes::write_dec;
use super::rows::Writer;
use crate::config::Size;
use crate::encode::{push_csi, push_decimal};
use crate::grid::{CellKind, Grid};
use crate::state::{
    Charset, Charsets, Cursor, DecMode, KittyFlags, Margins, SavedCursor, Screen, TabStops,
};

/// Writes what belongs to `screen` alone: its saved cursor, then its kitty keyboard stack. `with_1048` (mode `?1048`
/// is set) saves the cursor by setting that mode instead of `ESC 7`, which saves the same and sets the mode.
/// `screen` must be active in the target, its rows written, with origin mode reset, the whole screen as the margins,
/// the default character sets, autowrap set and IRM reset.
pub(super) fn write_screen(
    out: &mut Vec<u8>,
    writer: &mut Writer<'_>,
    screen: &Screen,
    with_1048: bool,
) {
    if let Some(saved) = &screen.saved {
        write_saved(out, writer, &screen.grid, saved, with_1048);
    }
    write_kitty(out, screen.kitty.current(), screen.kitty.saved());
}

/// Makes the target's cursor what `saved` holds, saves it, then puts back origin mode and the character sets. The
/// margins are the whole screen, so the place is written absolute even under origin mode.
fn write_saved(
    out: &mut Vec<u8>,
    writer: &mut Writer<'_>,
    grid: &Grid,
    saved: &SavedCursor,
    with_1048: bool,
) {
    let SavedCursor {
        cursor,
        charsets,
        origin,
    } = *saved;
    if origin {
        write_dec(out, DecMode::Origin, true);
    }
    write_place(out, writer, grid, cursor, 0);
    write_cursor_pen(out, writer, cursor);
    write_charsets(out, Charsets::default(), charsets);
    if with_1048 {
        write_dec(out, DecMode::SaveCursor1048, true);
    } else {
        out.extend_from_slice(b"\x1b7");
    }
    write_charsets(out, charsets, Charsets::default());
    if origin {
        write_dec(out, DecMode::Origin, false);
    }
}

/// Makes the target's pen the pen of `cursor`; its erase style follows from the pen.
pub(super) fn write_cursor_pen(out: &mut Vec<u8>, writer: &mut Writer<'_>, cursor: Cursor) {
    let pen = *writer.styles.get(cursor.pen());
    super::cells::write_pen(out, &mut writer.pen, &pen, writer.links);
}

/// Recreates a kitty keyboard stack from a fresh one: the oldest saved set is made current, each newer one and then
/// `current` pushed over it. The stack holds at most its depth, so no push drops a set.
fn write_kitty(out: &mut Vec<u8>, current: KittyFlags, saved: &[KittyFlags]) {
    let (first, pushed) = saved
        .split_first()
        .map_or((current, None), |(first, newer)| {
            (*first, Some(newer.iter().copied().chain([current])))
        });
    if !first.is_empty() {
        push_csi(out);
        out.push(b'=');
        push_decimal(out, u32::from(first.bits()));
        out.push(b'u');
    }
    for flags in pushed.into_iter().flatten() {
        push_csi(out);
        out.push(b'>');
        push_decimal(out, u32::from(flags.bits()));
        out.push(b'u');
    }
}

/// Makes the target's tab stops those of `tabs` on a screen `cols` wide, compared by behaviour: from the
/// default stops when `tabs` keeps the defaults beyond its width, else from none (`TBC 3`), a stop set (`HTS`) or
/// cleared (`TBC 0`) at each column that differs. Written after every row, which are written under the default stops.
pub(super) fn write_tabs(out: &mut Vec<u8>, tabs: &TabStops, cols: u16) {
    let defaults = tabs.defaults_beyond();
    if !defaults {
        push_csi(out);
        out.extend_from_slice(b"3g");
    }
    for col in 1..cols {
        let stop = tabs.is_stop(col);
        if stop == (defaults && TabStops::is_default_stop(col)) {
            continue;
        }
        push_csi(out);
        push_decimal(out, u32::from(col) + 1);
        out.push(b'G');
        if stop {
            out.extend_from_slice(b"\x1bH");
        } else {
            push_csi(out);
            out.push(b'g');
        }
    }
}

/// Sets the margins (DECSTBM) unless they are the whole screen; this homes the cursor.
pub(super) fn write_margins(out: &mut Vec<u8>, margins: Margins, size: Size) {
    if margins.top == 0 && margins.bottom == size.rows() - 1 {
        return;
    }
    push_csi(out);
    push_decimal(out, u32::from(margins.top) + 1);
    out.push(b';');
    push_decimal(out, u32::from(margins.bottom) + 1);
    out.push(b'r');
}

/// Changes the target's character sets from `from` to `to`: a designation for each slot that differs, then SO or SI.
/// None of them clears a pending wrap.
pub(super) fn write_charsets(out: &mut Vec<u8>, from: Charsets, to: Charsets) {
    // Array patterns: a third slot makes these lines fail to compile until it has a designator.
    let [from_g0, from_g1] = from.g;
    let [to_g0, to_g1] = to.g;
    for (designator, was, now) in [(b'(', from_g0, to_g0), (b')', from_g1, to_g1)] {
        if was != now {
            let set = match now {
                Charset::Ascii => b'B',
                Charset::DecSpecialGraphics => b'0',
            };
            out.extend_from_slice(&[0x1b, designator, set]);
        }
    }
    if from.gl != to.gl {
        out.push(if to.gl == 0 { 0x0f } else { 0x0e });
    }
}

/// Moves the target's cursor to the place of `cursor` (`CUP`, the row counted from `top`: the top margin under origin
/// mode, else 0) and recreates its pending wrap by printing again the cell it is pending on, in that cell's style:
/// the head of a wide character whose spacer is in the last column. The target must have autowrap set, IRM reset
/// and ASCII in GL, so the cell prints as it is; the pen is the cell's after.
///
/// A wrap pending anywhere but the last column, or on a leading spacer (no print leaves one with a wrap pending), is
/// not recreated: printing makes neither.
pub(super) fn write_place(
    out: &mut Vec<u8>,
    writer: &mut Writer<'_>,
    grid: &Grid,
    cursor: Cursor,
    top: u16,
) {
    let row = &grid.rows()[usize::from(cursor.row())];
    let cells = row.cells();
    let last = cells.len() - 1;
    let reprint = if cursor.pending_wrap() && usize::from(cursor.col()) == last {
        match cells[last].kind() {
            CellKind::Narrow => Some(last),
            CellKind::Spacer => last.checked_sub(1),
            CellKind::Wide | CellKind::LeadingSpacer => None,
        }
    } else {
        None
    };
    let col = reprint.map_or(u32::from(cursor.col()), |col| {
        u32::try_from(col).unwrap_or(u32::MAX)
    });
    push_csi(out);
    push_decimal(out, u32::from(cursor.row().saturating_sub(top)) + 1);
    out.push(b';');
    push_decimal(out, col + 1);
    out.push(b'H');
    if let Some(col) = reprint {
        writer.write_cell(out, row, col, cells[col]);
    }
}
