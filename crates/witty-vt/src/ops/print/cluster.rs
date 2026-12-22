//! Mode 2027. Test the preceding cell and the next scalar together, even
//! across feeds. No pending string delays output or grows past the cell cap.
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::{Cell, CellKind, PrintOpts, State, advance, leave_leading_spacer, mark_target};
use crate::grid::MAX_ZERO_WIDTH_PER_CELL;

pub(super) fn extend(state: &mut State, c: char, opts: PrintOpts) -> bool {
    let screen = state.screens.active_mut();
    let Some((row, col)) = mark_target(screen) else {
        return false;
    };
    let cells = &screen.grid.rows()[usize::from(row)];
    let head = cells.cells()[col];
    let marks = cells.zero_width(col);
    let mut buf = [0; (MAX_ZERO_WIDTH_PER_CELL + 2) * 4];
    let first = head.ch().encode_utf8(&mut buf).len();
    let end = first + marks.len();
    buf[first..end].copy_from_slice(marks.as_bytes());
    let len = end + c.encode_utf8(&mut buf[end..]).len();
    let Ok(text) = std::str::from_utf8(&buf[..len]) else {
        return false;
    };
    if text.graphemes(true).nth(1).is_some() {
        return false;
    }
    if marks.chars().count() >= MAX_ZERO_WIDTH_PER_CELL {
        return true;
    }
    let wide = text.width() >= 2;
    if wide == (head.kind() == CellKind::Wide) {
        let cells = screen.grid.row_mut(row);
        cells.push_zero_width(col, c);
        cells.record_origin(opts.elsewhere);
        return true;
    }
    // A selector or second regional indicator can change the width. A
    // cluster promoted at the last column wraps like a single wide glyph.
    let Ok(x) = u16::try_from(col) else {
        return false;
    };
    let cols = screen.last_col() + 1;
    if wide && x + 1 == cols && (cols < 2 || !opts.autowrap) {
        screen.grid.row_mut(row).push_zero_width(col, c);
        return true;
    }
    screen.cursor.move_to_col(x);
    if wide && x + 1 == cols {
        leave_leading_spacer(screen);
        super::super::graphics::motion::wrap(state);
    }
    let cursor = state.screens.active().cursor;
    let (y, x) = (cursor.row(), cursor.col());
    if state.graphics.has_placements() {
        super::super::graphics::erase_region(state, (y, x), (y, x + u16::from(wide)));
    }
    let screen = state.screens.active_mut();
    screen.grid.clear_wide_pair(y, x);
    if wide {
        screen.grid.clear_wide_pair(y, x + 1);
    }
    let cells = screen.grid.row_mut(y);
    let x = usize::from(x);
    cells.record_origin(opts.elsewhere);
    let cell = Cell::new(head.ch(), head.style());
    if wide {
        cells.put(x, cell.with_kind(CellKind::Wide));
        cells.put(
            x + 1,
            Cell::new(' ', head.style()).with_kind(CellKind::Spacer),
        );
    } else {
        cells.put(x, cell);
    }
    for ch in text[first..].chars() {
        cells.push_zero_width(x, ch);
    }
    advance(screen, if wide { 2 } else { 1 }, opts);
    true
}
