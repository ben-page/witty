//! Index, reverse index, scrolling and margins.

use std::num::NonZeroU16;

use super::graphics::motion;
use crate::ops::{Ctx, cursor};
use crate::state::DecMode;

/// Moves down, scrolling at the bottom margin (IND).
pub(crate) fn index(ctx: &mut Ctx<'_>) {
    motion::linefeed(ctx);
}

/// Moves to the start of the next line (NEL).
pub(crate) fn newline(ctx: &mut Ctx<'_>) {
    motion::linefeed(ctx);
    ctx.screen().carriage_return();
}

/// Moves up, scrolling the region down at the top margin (RI).
pub(crate) fn reverse_index(ctx: &mut Ctx<'_>) {
    let screen = ctx.screen();
    screen.cursor.clear_pending_wrap();
    let row = screen.cursor.row();
    if row == screen.margins.top {
        let blank = screen.blank();
        if screen.in_columns() {
            let region = screen.margins.region();
            motion::rotate(ctx.state, region.clone(), 1, |s| {
                s.scroll_region(region, 1, blank, false);
            });
        }
    } else {
        screen.cursor.move_to_row(row.saturating_sub(1));
    }
}

/// Scrolls the region up `n` rows (SU). The cursor and the pending wrap stay.
pub(crate) fn up(ctx: &mut Ctx<'_>, n: NonZeroU16) {
    let n = n.get();
    let screen = ctx.screen();
    let blank = screen.blank();
    let region = screen.margins.region();
    motion::rotate(ctx.state, region.clone(), -i32::from(n), |s| {
        s.scroll_region(region, n, blank, true);
    });
}

/// Scrolls the region down `n` rows (SD). The cursor and the pending wrap stay.
pub(crate) fn down(ctx: &mut Ctx<'_>, n: NonZeroU16) {
    let n = n.get();
    let screen = ctx.screen();
    let blank = screen.blank();
    let region = screen.margins.region();
    motion::rotate(ctx.state, region.clone(), i32::from(n), |s| {
        s.scroll_region(region, n, blank, false);
    });
}

/// Sets the top and bottom margins (DECSTBM) to rows `top` and `bottom` (0-based, inclusive) and homes the
/// cursor.
///
/// A `bottom` of `None` or past the last row means the last row; a region of fewer than two rows is ignored.
pub(crate) fn set_margins(ctx: &mut Ctx<'_>, top: u16, bottom: Option<u16>) {
    let origin = ctx.state.modes.dec(DecMode::Origin);
    let screen = ctx.screen();
    let last = screen.grid.size().rows() - 1;
    let bottom = match bottom {
        Some(bottom) if bottom <= last => bottom,
        _ => last,
    };
    if bottom > top {
        screen.margins.top = top;
        screen.margins.bottom = bottom;
        cursor::go_to(screen, origin, 0, 0);
    }
}

/// DECSLRM, after conversion to zero-based coordinates.
pub(crate) fn set_columns(ctx: &mut Ctx<'_>, left: u16, right: Option<u16>) {
    let origin = ctx.state.modes.dec(DecMode::Origin);
    let screen = ctx.screen();
    let last = screen.grid.size().cols() - 1;
    let right = right.unwrap_or(last).min(last);
    if right > left {
        screen.margins.left = left;
        screen.margins.right = right;
        cursor::go_to(screen, origin, 0, 0);
    }
}

/// DECFI and DECBI move one column, shifting the rectangular region
/// horizontally at its edge without moving the cursor into the side strip.
pub(crate) fn column_index(ctx: &mut Ctx<'_>, forward: bool) {
    use crate::grid::CellKind;
    let screen = ctx.screen();
    screen.cursor.clear_pending_wrap();
    let m = screen.margins;
    let col = screen.cursor.col();
    if col != (if forward { m.right } else { m.left }) {
        let next = if forward {
            (col + 1).min(screen.grid.size().cols() - 1)
        } else {
            col.saturating_sub(1)
        };
        screen.cursor.move_to_col(next);
        return;
    }
    if !m.region().contains(&screen.cursor.row()) {
        return;
    }
    let blank = screen.blank();
    let left = usize::from(m.left);
    let end = usize::from(m.right) + 1;
    for row in m.region() {
        screen.grid.split_pair(row, m.left, blank);
        screen.grid.split_pair(row, m.right + 1, blank);
        let cells = screen.grid.row_mut(row);
        if forward {
            cells.delete_cells(left, 1, end, blank);
            if cells.cells()[left].kind() == CellKind::Spacer {
                cells.put(left, blank);
            }
        } else {
            cells.insert_cells(left, 1, end, blank);
            if cells.cells()[end - 1].kind() == CellKind::Wide {
                cells.put(end - 1, blank);
            }
        }
    }
}
