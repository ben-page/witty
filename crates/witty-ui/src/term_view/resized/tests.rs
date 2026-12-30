//! A selection (or search match) across an update that brings a new size: it stays while its text
//! reads the same at its positions, and goes when that text changed or was cut off (#793).

use witty_protocol::{Pos, PosRange, ScreenView, TermUpdate};

use crate::selection::SelKind;
use crate::term_view::TermView;
use crate::term_view::tests::{p, row, sel, update, view_with, wide_row};

fn alt(line: u64, offset: u32) -> Pos {
    Pos::new(ScreenView::Alternate, line, offset)
}

/// A full update of `cols` columns whose rows are `rows`: each one's start and text.
fn sized(cols: u16, rows: &[(Pos, &str)]) -> TermUpdate {
    let changed = (0..).zip(rows).map(|(i, (_, t))| row(i, t)).collect();
    let mut u = update(cols, u16::try_from(rows.len()).unwrap(), true, changed);
    u.row_starts = Some(rows.iter().map(|(start, _)| *start).collect());
    u.oldest = Pos::new(rows[0].0.screen, 0, 0);
    u
}

fn view(cols: u16, rows: &[(Pos, &str)]) -> TermView {
    let mut v = TermView::default();
    v.apply(&sized(cols, rows));
    v
}

#[test]
fn a_redraw_in_the_same_update_as_the_new_size_drops_the_selection() {
    let mut v = view(8, &[(alt(0, 0), "one two"), (alt(1, 0), "three")]);
    let s = sel(alt(0, 4), alt(0, 6), SelKind::Cell);
    // The program wrapped its text at the new width: "two" is on the next row.
    let redrawn = sized(6, &[(alt(0, 0), "one"), (alt(1, 0), "two")]);
    assert!(!v.selection_survives(&s, &redrawn));
    // Redrawn with the selected text where it was: kept, whatever the other rows show.
    let redrawn = sized(7, &[(alt(0, 0), "one two"), (alt(1, 0), "new")]);
    assert!(v.selection_survives(&s, &redrawn));
}

#[test]
fn a_new_height_alone_compares_the_text_too() {
    let mut v = view_with(&["abcde", "fghij", "klmno"]);
    let s = sel(p(7, 3), p(7, 7), SelKind::Cell);
    let same = sized(5, &[(p(7, 0), "abcde"), (p(7, 5), "fghij")]);
    assert!(v.selection_survives(&s, &same));
    let edited = sized(5, &[(p(7, 0), "abcde"), (p(7, 5), "ZZZZZ")]);
    assert!(!v.selection_survives(&s, &edited));
}

#[test]
fn a_reflow_to_any_width_keeps_the_selection() {
    let mut v = view_with(&["abcde", "fghij", "klmno"]);
    let s = sel(p(7, 3), p(8, 1), SelKind::Cell);
    let wider = sized(10, &[(p(7, 0), "abcdefghij"), (p(8, 0), "klmno")]);
    assert!(v.selection_survives(&s, &wider));
    let narrower = sized(
        3,
        &[
            (p(7, 0), "abc"),
            (p(7, 3), "def"),
            (p(7, 6), "ghi"),
            (p(7, 9), "j"),
            (p(8, 0), "klm"),
            (p(8, 3), "no"),
        ],
    );
    assert!(v.selection_survives(&s, &narrower));
    // Part of it scrolled above the viewport, or below it: not lost.
    let below = sized(3, &[(p(7, 6), "ghi"), (p(7, 9), "j")]);
    assert!(v.selection_survives(&s, &below));
    let above = sized(3, &[(p(7, 0), "abc"), (p(7, 3), "def")]);
    assert!(v.selection_survives(&s, &above));
}

#[test]
fn a_position_moved_by_cutting_a_wrapped_row_drops_the_selection() {
    // Row 0 wraps onto row 1. The alternate screen cuts row 0 at 4 cells, so row 1 starts there.
    let mut v = view(6, &[(alt(0, 0), "abcdef"), (alt(0, 6), "ghi")]);
    let s = sel(alt(0, 6), alt(0, 7), SelKind::Cell);
    let cut = sized(4, &[(alt(0, 0), "abcd"), (alt(0, 4), "ghi")]);
    assert!(!v.selection_survives(&s, &cut));
}

#[test]
fn text_cut_off_by_a_narrower_width_drops_the_selection() {
    let rows = [(alt(0, 0), "one two"), (alt(1, 0), "one two")];
    let cut = sized(4, &[(alt(0, 0), "one"), (alt(1, 0), "one")]);
    for line in [0, 1] {
        let mut v = view(8, &rows);
        let two = sel(alt(line, 4), alt(line, 6), SelKind::Cell);
        assert!(!v.selection_survives(&two, &cut), "line {line}");
        let one = sel(alt(line, 0), alt(line, 2), SelKind::Cell);
        assert!(v.selection_survives(&one, &cut), "line {line}");
        // Only blanks past the text were cut.
        let mut v = view(8, &[(alt(0, 0), "one"), (alt(1, 0), "one")]);
        let blanks = sel(alt(line, 0), alt(line, 6), SelKind::Cell);
        assert!(v.selection_survives(&blanks, &cut), "line {line}");
    }
    // On the primary screen: the line ends on screen, before the selected text.
    let mut v = view(8, &[(p(0, 0), "one two"), (p(1, 0), "$")]);
    let two = sel(p(0, 4), p(0, 6), SelKind::Cell);
    let shorter = sized(4, &[(p(0, 0), "one"), (p(1, 0), "$")]);
    assert!(!v.selection_survives(&two, &shorter));
}

#[test]
fn a_wide_character_that_wraps_early_keeps_the_selection() {
    // "abcd中": at 5 columns the last cell of row 0 is a leading spacer, which no offset counts.
    let mut one = update(6, 2, true, vec![wide_row(0, "abcd", "中"), row(1, "x")]);
    one.row_starts = Some(vec![p(0, 0), p(1, 0)]);
    let mut early = update(5, 2, true, vec![row(0, "abcd"), wide_row(1, "", "中")]);
    early.row_starts = Some(vec![p(0, 0), p(0, 4)]);
    let s = sel(p(0, 3), p(0, 5), SelKind::Cell);
    let mut v = TermView::default();
    v.apply(&one);
    assert!(v.selection_survives(&s, &early));
    v.apply(&early);
    assert!(v.selection_survives(&s, &one));
}

#[test]
fn a_block_goes_when_a_new_width_wraps_its_rows() {
    let rows = [(p(0, 0), "abcdef"), (p(1, 0), "ghijkl")];
    let block = sel(p(0, 1), p(1, 2), SelKind::Block);
    let mut v = view(6, &rows);
    assert!(v.selection_survives(&block, &sized(9, &rows)), "unwrapped");
    let wrapped = sized(
        4,
        &[
            (p(0, 0), "abcd"),
            (p(0, 4), "ef"),
            (p(1, 0), "ghij"),
            (p(1, 4), "kl"),
        ],
    );
    assert!(!v.selection_survives(&block, &wrapped));
    // And when it unwraps rows the block was made on.
    let mut v = TermView::default();
    v.apply(&wrapped);
    assert!(!v.selection_survives(&block, &sized(6, &rows)));
    // The same width keeps the rectangle.
    let taller = sized(
        4,
        &[
            (p(0, 0), "abcd"),
            (p(0, 4), "ef"),
            (p(1, 0), "ghij"),
            (p(1, 4), "kl"),
            (p(2, 0), ""),
        ],
    );
    assert!(v.selection_survives(&block, &taller));
}

#[test]
fn a_search_match_follows_the_same_rule() {
    let mut v = view(8, &[(alt(0, 0), "one two"), (alt(1, 0), "three")]);
    let two = PosRange::new(alt(0, 4), alt(0, 6));
    let moved = sized(6, &[(alt(0, 0), "one"), (alt(1, 0), "two")]);
    assert!(!v.range_survives(two, &moved));
    let same = sized(7, &[(alt(0, 0), "one two"), (alt(1, 0), "three")]);
    assert!(v.range_survives(two, &same));
}

#[test]
fn the_text_under_a_preedit_is_compared_not_the_preedit() {
    let mut v = TermView::default();
    let mut u = sized(8, &[(alt(0, 0), "one two"), (alt(1, 0), "three")]);
    (u.cursor.row, u.cursor.col, u.cursor.visible) = (0, 4, true);
    v.apply(&u);
    let preedit = crate::ime::Preedit {
        text: "xy".into(),
        active: None,
    };
    let mut cells = Vec::new();
    let caret = crate::ime::layout(&preedit, 4, 8, &mut cells);
    v.set_preedit(Some((&cells, caret)));
    assert!(v.preedit_drawn());
    let s = sel(alt(0, 4), alt(0, 6), SelKind::Cell);
    let same = sized(7, &[(alt(0, 0), "one two"), (alt(1, 0), "three")]);
    assert!(v.selection_survives(&s, &same));
}
