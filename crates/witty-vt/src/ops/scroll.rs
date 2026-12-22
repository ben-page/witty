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
        let region = screen.margins.region();
        motion::rotate(ctx.state, region.clone(), 1, |s| {
            s.grid.scroll_down(region, 1, blank);
        });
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
        s.grid.scroll_up(region, n, blank);
    });
}

/// Scrolls the region down `n` rows (SD). The cursor and the pending wrap stay.
pub(crate) fn down(ctx: &mut Ctx<'_>, n: NonZeroU16) {
    let n = n.get();
    let screen = ctx.screen();
    let blank = screen.blank();
    let region = screen.margins.region();
    motion::rotate(ctx.state, region.clone(), i32::from(n), |s| {
        s.grid.scroll_down(region, n, blank);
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
