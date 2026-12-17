//! Select mode's row and word geometry (pure): which [`Motion`] a key makes,
//! where a move lands on a row or by words, and the rows and scroll a move
//! past the viewport needs.

use egui::{Key, Modifiers};
use witty_protocol::DecodedCell;

use super::SelectView;
use super::queue::Motion;
use crate::cell::Cell;

/// Whether `cell` belongs to a word: a letter or digit, or one of
/// `word_chars` (the rule the server's word spans use).
pub(super) fn is_word_cell(cell: &DecodedCell, word_chars: &str) -> bool {
    cell.text
        .chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || word_chars.contains(c))
}

/// Where a move along the row (`Rows` excepted) from `at` lands.
pub(super) fn along_row(m: Motion, at: Cell, v: &SelectView<'_>) -> Cell {
    let Cell { row, col } = at;
    let cols = v.cols;
    let on_row = |col| Cell { row, col };
    match m {
        Motion::Left => on_row(step_off_spacer(v, row, col.saturating_sub(1), false)),
        Motion::Right => on_row(step_off_spacer(v, row, (col + 1).min(cols - 1), true)),
        Motion::Home => on_row(0),
        Motion::End => on_row(
            (0..cols)
                .rev()
                .find(|&c| v.cell(row, c).is_some_and(|x| !x.text.trim().is_empty()))
                .unwrap_or(0),
        ),
        Motion::WordLeft => word_left(v, at),
        Motion::WordRight => word_right(v, at),
        Motion::Rows(_) => at,
    }
}

/// The move a key makes in a view of `rows` rows; `None` for any other key.
/// Ctrl makes Left and Right word moves; Alt is no move.
pub(super) fn motion(key: Key, mods: Modifiers, rows: u16) -> Option<Motion> {
    if mods.alt || mods.mac_cmd {
        return None;
    }
    let page = i32::from(rows.max(1));
    Some(match key {
        Key::ArrowLeft if mods.ctrl => Motion::WordLeft,
        Key::ArrowRight if mods.ctrl => Motion::WordRight,
        Key::ArrowLeft => Motion::Left,
        Key::ArrowRight => Motion::Right,
        Key::ArrowUp => Motion::Rows(-1),
        Key::ArrowDown => Motion::Rows(1),
        Key::PageUp => Motion::Rows(-page),
        Key::PageDown => Motion::Rows(page),
        Key::Home => Motion::Home,
        Key::End => Motion::End,
        _ => return None,
    })
}

/// How far rows may be owed from viewport row `row`: up to the oldest row of
/// history, down to the live bottom. Scrolling does not change these bounds
/// (it moves the row and the room together).
pub(super) fn row_bounds(row: u16, v: &SelectView<'_>) -> (i32, i32) {
    let up_room = i64::from(v.up_room());
    let down_room = i64::from(v.viewport_offset);
    let last = i64::from(v.rows().saturating_sub(1));
    let row = i64::from(row);
    let clamp = |x: i64| i32::try_from(x).unwrap_or(if x < 0 { i32::MIN } else { i32::MAX });
    (clamp(-(row + up_room)), clamp(last - row + down_room))
}

/// The scroll (positive: back into history) that brings viewport row
/// `target` on screen, within the history and down to the live bottom.
pub(super) fn scroll_needed(target: i64, v: &SelectView<'_>) -> i32 {
    let last = i64::from(v.rows().saturating_sub(1));
    let rows = if target < 0 {
        (-target).min(i64::from(v.up_room()))
    } else if target > last {
        -(target - last).min(i64::from(v.viewport_offset))
    } else {
        0
    };
    i32::try_from(rows).unwrap_or(0)
}

/// `col`, or its neighbour when it is a wide character's spacer: the next
/// cell when moving `forward` (unless at the row's end), else the
/// character's first cell.
pub(super) fn step_off_spacer(v: &SelectView<'_>, row: u16, col: u16, forward: bool) -> u16 {
    if !v.cell(row, col).is_some_and(|c| c.wide_spacer) {
        return col;
    }
    if forward && col + 1 < v.cols {
        col + 1
    } else {
        col.saturating_sub(1)
    }
}

/// Whether the viewport cell at flat index `i` (row-major) is part of a word;
/// a spacer takes its wide character's class.
fn word_at(v: &SelectView<'_>, i: usize) -> bool {
    let cell = |i: usize| v.cells.get(i);
    match cell(i) {
        Some(c) if c.wide_spacer && i > 0 => {
            cell(i - 1).is_some_and(|c| is_word_cell(c, v.word_chars))
        }
        Some(c) => is_word_cell(c, v.word_chars),
        None => false,
    }
}

/// Whether flat cells `i` and `i + 1` belong to one logical line: on the same
/// row, or across a row edge the line wraps over (the next row continues
/// the same line). A word never spans a hard line break, as the server's
/// word spans never do.
fn joined(v: &SelectView<'_>, i: usize) -> bool {
    let cols = usize::from(v.cols.max(1));
    if !(i + 1).is_multiple_of(cols) {
        return true;
    }
    let row = i / cols;
    match (v.row_starts.get(row), v.row_starts.get(row + 1)) {
        (Some(this), Some(next)) => this.screen == next.screen && this.line == next.line,
        _ => false,
    }
}

/// The viewport cell at flat index `i`.
fn cell_at(v: &SelectView<'_>, i: usize) -> Cell {
    let cols = usize::from(v.cols.max(1));
    Cell {
        row: u16::try_from(i / cols).unwrap_or(u16::MAX),
        col: u16::try_from(i % cols).unwrap_or(0),
    }
}

/// The flat index (row-major) of viewport cell `at`.
fn index_of(v: &SelectView<'_>, at: Cell) -> usize {
    usize::from(at.row) * usize::from(v.cols) + usize::from(at.col)
}

/// The start of the next word after `at`, going on across the visible rows.
/// When no word follows, the last cell at or after `at` holding text (never
/// a wide character's spacer): the end of the text; `at` when there is none.
fn word_right(v: &SelectView<'_>, at: Cell) -> Cell {
    let n = usize::from(v.rows()) * usize::from(v.cols);
    let mut i = index_of(v, at);
    // The rest of the word under the cursor, up to its line's end.
    while i < n && word_at(v, i) {
        let goes_on = joined(v, i);
        i += 1;
        if !goes_on {
            break;
        }
    }
    while i < n && !word_at(v, i) {
        i += 1;
    }
    if i < n {
        return cell_at(v, i);
    }
    let start = index_of(v, at);
    let holds_text = |i: &usize| {
        v.cells
            .get(*i)
            .is_some_and(|c| !c.wide_spacer && !c.text.trim().is_empty())
    };
    (start..n)
        .rev()
        .find(holds_text)
        .map_or(at, |i| cell_at(v, i))
}

/// The start of the word before `at` (or of the word it is in), going back
/// across the visible rows; the first cell when none precedes.
fn word_left(v: &SelectView<'_>, at: Cell) -> Cell {
    let mut i = index_of(v, at);
    if i == 0 {
        return Cell::default();
    }
    i -= 1;
    while i > 0 && !word_at(v, i) {
        i -= 1;
    }
    while i > 0 && word_at(v, i - 1) && joined(v, i - 1) {
        i -= 1;
    }
    cell_at(v, i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::select_mode::tests::{COLS, Fixture, cells};

    fn at(row: u16, col: u16) -> Cell {
        Cell { row, col }
    }

    fn fixture(texts: &[&str; 3]) -> Fixture {
        let mut f = Fixture::new(0, 3);
        f.cells = cells(texts);
        f
    }

    fn right(f: &Fixture, from: Cell) -> Cell {
        along_row(Motion::WordRight, from, &f.view())
    }

    #[test]
    fn ctrl_right_with_no_word_after_stops_at_the_end_of_the_text() {
        let f = fixture(&["ab cd", "", ""]);
        assert_eq!(right(&f, at(0, 3)), at(0, 4));
        assert_eq!(right(&f, at(0, 4)), at(0, 4));
        assert_eq!(right(&f, at(0, 7)), at(0, 7));

        let f = fixture(&["ab ;;", "", ""]);
        assert_eq!(right(&f, at(0, 0)), at(0, 4));

        let f = fixture(&["ab", "", "  x"]);
        assert_eq!(right(&f, at(0, 0)), at(2, 2));

        let mut f = fixture(&["ab 漢", "", ""]);
        // The wide character's text sits at col 3 ("漢" is one cell here);
        // its spacer at col 4 carries text too, so only `wide_spacer` marks it.
        let row = &mut f.cells[..usize::from(COLS)];
        row[3].text = "漢".to_owned();
        row[4].text = "漢".to_owned();
        row[4].wide_spacer = true;
        assert_eq!(right(&f, at(0, 3)), at(0, 3));
    }
}
