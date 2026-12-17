use witty_protocol::{Pos, ScreenView, flags};
use witty_render::SelRange;

use super::super::tests::{next, view_with};
use crate::ime::Preedit;

/// Viewport cells (`row0`, `col0`) to (`row1`, `col1`).
fn cells(row0: u16, col0: u16, row1: u16, col1: u16) -> [SelRange; 1] {
    [SelRange {
        start: (row0, col0),
        end: (row1, col1),
        block: false,
    }]
}

/// The rows `view_with`'s view starts at: "abcde" and "fghij" are line 7, "klmno" line 8.
const ROWS: [&str; 3] = ["abcde", "fghij", "klmno"];

#[test]
fn same_text_is_unchanged() {
    let mut v = view_with(&ROWS);
    // "gh", on the second row.
    let gh = cells(1, 1, 1, 2);
    assert!(v.cells_unchanged(&gh, &next(&[(1, "fghij")])));
    assert!(v.cells_unchanged(&gh, &next(&[(0, "abcde"), (1, "fghij"), (2, "klmno")])));
    // A new style on the same text (`watch -d`) is no change either.
    let mut bold = next(&[(1, "fghij")]);
    bold.changed[0].runs[0].style.flags = flags::BOLD;
    assert!(v.cells_unchanged(&gh, &bold));
    // Nothing changed: nothing to compare.
    assert!(v.cells_unchanged(&gh, &next(&[])));
}

#[test]
fn a_change_inside_the_cells_is_a_change() {
    let mut v = view_with(&ROWS);
    let gh = cells(1, 1, 1, 2);
    assert!(!v.cells_unchanged(&gh, &next(&[(1, "fgXij")])));
    // A zero-width char added to a covered cell is part of its text.
    let mut accent = next(&[(1, "fghij")]);
    accent.changed[0].zerowidth = vec![(1, "\u{301}".into())];
    assert!(!v.cells_unchanged(&gh, &accent));
    // Over two rows: a change on either is one.
    let wrapped = cells(0, 3, 1, 1);
    assert!(!v.cells_unchanged(&wrapped, &next(&[(0, "abcXe")])));
    assert!(!v.cells_unchanged(&wrapped, &next(&[(1, "Xghij")])));
}

#[test]
fn a_change_outside_the_cells_is_not() {
    let mut v = view_with(&ROWS);
    let gh = cells(1, 1, 1, 2);
    // The same row beside them, and other rows.
    assert!(v.cells_unchanged(&gh, &next(&[(1, "XghYZ")])));
    assert!(v.cells_unchanged(&gh, &next(&[(0, "xxxxx"), (2, "zzzzz")])));
    // Over two rows: the cells before the first's start and after the last's end.
    let wrapped = cells(0, 3, 1, 1);
    assert!(v.cells_unchanged(&wrapped, &next(&[(0, "XYcde"), (1, "fgXYZ")])));
}

#[test]
fn a_moved_row_start_is_a_change() {
    let mut v = view_with(&ROWS);
    let gh = cells(1, 1, 1, 2);
    // The second row shows the same text, but it now starts another line.
    let line = |l: u64, o: u32| Pos::new(ScreenView::Primary, l, o);
    let mut moved = next(&[(1, "fghij")]);
    moved.row_starts = Some(vec![line(7, 0), line(8, 0), line(9, 0)]);
    assert!(!v.cells_unchanged(&gh, &moved));
    // An update without row starts keeps the last set: nothing moved.
    let mut kept = next(&[(1, "fghij")]);
    kept.row_starts = None;
    assert!(v.cells_unchanged(&gh, &kept));
    // A row they do not cover moved: not theirs to compare.
    let mut other = next(&[(1, "fghij"), (2, "klmno")]);
    other.row_starts = Some(vec![line(7, 0), line(7, 5), line(9, 0)]);
    assert!(v.cells_unchanged(&gh, &other));
}

#[test]
fn a_moved_row_start_with_no_row_redrawn_is_a_change() {
    let mut v = view_with(&ROWS);
    let gh = cells(1, 1, 1, 2);
    let line = |l: u64, o: u32| Pos::new(ScreenView::Primary, l, o);
    // No row is redrawn, but the second row now starts another line: its text left with it.
    let mut moved = next(&[]);
    moved.row_starts = Some(vec![line(7, 0), line(8, 0), line(9, 0)]);
    assert!(!v.cells_unchanged(&gh, &moved));
    // Over two rows, the first moved.
    let wrapped = cells(0, 3, 1, 1);
    let mut first = next(&[]);
    first.row_starts = Some(vec![line(6, 0), line(7, 5), line(8, 0)]);
    assert!(!v.cells_unchanged(&wrapped, &first));
    // A row they do not cover moved: not theirs to compare.
    let mut other = next(&[]);
    other.row_starts = Some(vec![line(7, 0), line(7, 5), line(9, 0)]);
    assert!(v.cells_unchanged(&gh, &other));
}

#[test]
fn a_new_size_or_offset_is_a_change() {
    let mut v = view_with(&ROWS);
    let gh = cells(1, 1, 1, 2);
    let mut wider = next(&[]);
    wider.cols = 6;
    assert!(!v.cells_unchanged(&gh, &wider), "a new width");
    let mut taller = next(&[]);
    taller.rows = 4;
    assert!(!v.cells_unchanged(&gh, &taller), "a new height");
    let mut scrolled = next(&[]);
    scrolled.viewport_offset = 1;
    assert!(!v.cells_unchanged(&gh, &scrolled), "scrolled back");
}

#[test]
fn under_a_preedit_the_real_cells_are_compared() {
    let mut v = view_with(&ROWS);
    // A preedit "zz" drawn at the cursor, (0, 0), over "ab".
    let mut laid = Vec::new();
    let preedit = Preedit {
        text: "zz".into(),
        active: None,
    };
    let caret = crate::ime::layout(&preedit, 0, 5, &mut laid);
    v.set_preedit(Some((&laid, caret)));
    assert_eq!(v.grid.row(0)[0].text, "z", "the grid shows the preedit");
    let abc = cells(0, 0, 0, 2);
    assert!(
        v.cells_unchanged(&abc, &next(&[(0, "abcde")])),
        "the same text under the preedit"
    );
    assert!(!v.cells_unchanged(&abc, &next(&[(0, "aXcde")])));
    assert!(
        !v.cells_unchanged(&abc, &next(&[(0, "zzcde")])),
        "the preedit's text is not what the cells held"
    );
}
