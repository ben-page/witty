//! Where a pane draws its terminal's grid when the terminal is not at the pane's size: something
//! else (typing into a preview) resized it, and the pane holds its own size back until its window
//! is in use.

use egui::{Rect, pos2, vec2};

/// Where a pane whose grid rect `pane` holds `pane_dims` cells (columns, rows) draws a terminal of
/// `term_dims`, with cells of `cell_pt` points. At the pane's size that is `pane` itself, its
/// sub-cell remainder at the bottom and right. At any other size it is the terminal's own size,
/// its bottom-left corner on the pane's: a larger terminal reaches above the pane and past its
/// right edge, so the pane (its clip) shows its bottom rows and left columns.
#[must_use]
pub(crate) fn drawn_rect(
    pane: Rect,
    pane_dims: (u16, u16),
    term_dims: (u16, u16),
    cell_pt: (f32, f32),
) -> Rect {
    if term_dims == pane_dims {
        return pane;
    }
    let size = vec2(
        f32::from(term_dims.0) * cell_pt.0,
        f32::from(term_dims.1) * cell_pt.1,
    );
    Rect::from_min_size(pos2(pane.left(), pane.bottom() - size.y), size)
}
