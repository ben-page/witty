//! The print path: characters into cells, with wide characters, autowrap and zero-width marks.

mod cluster;
use super::edit::make_room;
use crate::grid::{Cell, CellKind};
use crate::state::{AnsiMode, DecMode, Screen, State};
use crate::width::{Width, width};

/// The modes that shape how a character is written.
#[derive(Clone, Copy, Debug)]
struct PrintOpts {
    /// DECAWM: past the last column the text continues on the next row.
    autowrap: bool,
    /// IRM: characters push the rest of the row right instead of overwriting.
    insert: bool,
    elsewhere: bool,
}

impl PrintOpts {
    fn of(state: &State) -> Self {
        Self {
            elsewhere: state.elsewhere,
            autowrap: state.modes.dec(DecMode::AutoWrap),
            insert: state.modes.ansi(AnsiMode::Insert),
        }
    }
}

/// Prints `c` on the active screen: through the charset in GL, then by width. Characters that never print are
/// dropped.
pub(crate) fn print(state: &mut State, c: char) {
    let opts = PrintOpts::of(state);
    let screen = state.screens.active_mut();
    let c = if screen.charsets.is_ascii() {
        c
    } else {
        screen.charsets.translate(c)
    };
    if let Some(width) = width(c) {
        if state.modes.dec(DecMode::Graphemes) && cluster::extend(state, c, opts) {
            state.last_printed = Some(c);
            return;
        }
        if state.graphics.has_placements() {
            match width {
                Width::Wide => {
                    before_write(state, 2, true, opts);
                }
                Width::Narrow => {
                    before_write(state, 1, false, opts);
                }
                Width::Zero => {}
            }
        }
        write_char(state.screens.active_mut(), c, width, opts);
        state.last_printed = Some(c);
    }
}

/// Prints a run of bytes in 0x20..=0x7E. It is written in bulk when GL is ASCII and insert mode is off.
pub(crate) fn print_ascii(state: &mut State, run: &[u8]) {
    let opts = PrintOpts::of(state);
    let screen = state.screens.active_mut();
    if screen.charsets.is_ascii() && !opts.insert {
        let mut rest = run;
        // Keep the ordinary no-image fast path. With placements, check one run per row
        // before a soft wrap can join the row underneath it to its line.
        while !rest.is_empty() && state.graphics.has_placements() {
            let len = u16::try_from(rest.len()).unwrap_or(u16::MAX);
            let take = before_write(state, len, false, opts);
            let (chunk, tail) = rest.split_at(if opts.autowrap {
                usize::from(take)
            } else {
                rest.len()
            });
            write_ascii(state.screens.active_mut(), chunk, opts);
            rest = tail;
        }
        if !rest.is_empty() {
            write_ascii(state.screens.active_mut(), rest, opts);
        }
        state.last_printed = run.last().copied().map(char::from);
    } else {
        for &byte in run {
            print(state, char::from(byte));
        }
    }
}

/// Invalidate only ordinary placements touched by this write. Placeholder cells are
/// handled by the grid itself. Resolve the target before wrapping changes line numbers.
fn before_write(state: &mut State, len: u16, wide: bool, opts: PrintOpts) -> u16 {
    let screen = state.screens.active();
    let mut cols = screen.last_col() + 1;
    let mut row = screen.cursor.row();
    let mut col = screen.cursor.col();
    let crosses = wide && col + 1 == cols;
    if wide && (cols < 2 || (crosses && !opts.autowrap)) {
        return 0;
    }
    if opts.autowrap && (screen.cursor.pending_wrap() || crosses) {
        if crosses && !screen.cursor.pending_wrap() {
            leave_leading_spacer(state.screens.active_mut());
        }
        super::graphics::motion::wrap(state);
        row = state.screens.active().cursor.row();
        col = state.screens.active().cursor.col();
        cols = state.screens.active().last_col() + 1;
    }
    let take = len.min(cols - col);
    super::graphics::erase_region(state, (row, col), (row, col + take - 1));
    take
}

/// Writes `c` at the cursor, `width` columns wide, and advances. A zero-width `c` attaches to the previous cell
/// instead; a wide `c` that does not fit in the last column is dropped when autowrap is off.
fn write_char(screen: &mut Screen, c: char, width: Width, opts: PrintOpts) {
    let span = match width {
        Width::Zero => return attach_zero_width(screen, c, opts.elsewhere),
        Width::Narrow => 1,
        Width::Wide => 2,
    };
    let cols = screen.last_col() + 1;
    if span > cols {
        return;
    }
    settle_pending_wrap(screen, opts);
    if span == 2 && screen.cursor.col() + 1 == cols {
        if !opts.autowrap {
            return;
        }
        leave_leading_spacer(screen);
        screen.wrap_line();
    }
    let (row, col) = (screen.cursor.row(), screen.cursor.col());
    if opts.insert {
        make_room(screen, span);
    }
    screen.grid.clear_wide_pair(row, col);
    screen.grid.clear_wide_pair(row, col + span - 1);
    let pen = screen.cursor.pen();
    let cells = screen.grid.row_mut(row);
    cells.record_origin(opts.elsewhere);
    let col = usize::from(col);
    if span == 2 {
        cells.put(col, Cell::new(c, pen).with_kind(CellKind::Wide));
        cells.put(col + 1, Cell::new(' ', pen).with_kind(CellKind::Spacer));
    } else {
        cells.put(col, Cell::new(c, pen));
    }
    advance(screen, span, opts);
}

/// Writes a run of printable ASCII, with the result of calling [`write_char`] for each byte. The caller
/// guarantees GL is ASCII and insert mode is off.
fn write_ascii(screen: &mut Screen, run: &[u8], opts: PrintOpts) {
    let mut rest = run;
    while !rest.is_empty() {
        settle_pending_wrap(screen, opts);
        let (row, col) = (screen.cursor.row(), screen.cursor.col());
        let room = screen.last_col() + 1 - col;
        let take = u16::try_from(rest.len()).map_or(room, |len| len.min(room));
        let (chunk, tail) = rest.split_at(usize::from(take));
        // Without autowrap only the last byte survives past the right edge.
        rest = if opts.autowrap || tail.is_empty() {
            tail
        } else {
            &tail[tail.len() - 1..]
        };

        screen.grid.clear_wide_pair(row, col);
        screen.grid.clear_wide_pair(row, col + take - 1);
        let pen = screen.cursor.pen();
        let cells = screen.grid.row_mut(row);
        cells.record_origin(opts.elsewhere);
        cells.write_ascii(usize::from(col), chunk, pen);
        advance(screen, take, opts);
    }
}

/// Attaches the zero-width `c` to the cell before the cursor: the cursor's own cell while a wrap is pending, the
/// head of a wide character when that cell is its spacer. At column 0 and on a leading spacer it is dropped.
fn attach_zero_width(screen: &mut Screen, c: char, elsewhere: bool) {
    let Some((row, col)) = mark_target(screen) else {
        return;
    };
    let cells = screen.grid.row_mut(row);
    if cells.push_zero_width(col, c) {
        cells.record_origin(elsewhere);
    }
}

/// The cell a zero-width character attaches to; `None` where no character precedes it: column 0, or a leading
/// spacer under a pending wrap (a scroll can put one there), which holds no character.
fn mark_target(screen: &Screen) -> Option<(u16, usize)> {
    let cursor = screen.cursor;
    let row = cursor.row();
    let col = if cursor.pending_wrap() {
        usize::from(cursor.col())
    } else {
        usize::from(cursor.col().checked_sub(1)?)
    };
    let cells = screen.grid.rows()[usize::from(row)].cells();
    match cells[col].kind() {
        CellKind::Spacer => col.checked_sub(1).map(|head| (row, head)),
        CellKind::LeadingSpacer => None,
        _ => Some((row, col)),
    }
}

/// Starts the next row first when the last print left a wrap pending and autowrap still wants it.
fn settle_pending_wrap(screen: &mut Screen, opts: PrintOpts) {
    if screen.cursor.pending_wrap() {
        if opts.autowrap {
            screen.wrap_line();
        } else {
            screen.cursor.clear_pending_wrap();
        }
    }
}

/// Marks the last column as the empty end of a row whose wide character moved to the next.
fn leave_leading_spacer(screen: &mut Screen) {
    let (row, col) = (screen.cursor.row(), screen.cursor.col());
    screen.grid.clear_wide_pair(row, col);
    // A partial rectangle does not join rows on reflow. Only the
    // physical end of a soft-wrapped line may carry a leading spacer.
    let spacer = if screen.partial_width() {
        screen.blank()
    } else {
        Cell::new(' ', screen.cursor.erase()).with_kind(CellKind::LeadingSpacer)
    };
    let col = usize::from(col);
    screen.grid.row_mut(row).fill(col..col + 1, spacer);
}

/// Moves the cursor past `span` written columns; past the last column it stays there, wrap pending if autowrap.
fn advance(screen: &mut Screen, span: u16, opts: PrintOpts) {
    let last = screen.last_col();
    screen.cursor.advance(span, last, opts.autowrap);
}

#[cfg(test)]
mod tests;
