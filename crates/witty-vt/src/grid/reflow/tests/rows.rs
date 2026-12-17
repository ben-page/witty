//! Resizing the rows of a grid, and truncating its columns.

use super::*;

#[test]
fn rows_shrink_pushes_only_to_keep_the_cursor() {
    let mut grid = grid(5, 4, 10, &["a", "b", "c", "d"]);
    let resized = grid.resize_rows(2, cursor(3, 1));
    assert_eq!(resized.cursor, cursor(1, 1));
    assert_eq!(resized.moved, -2);
    assert_eq!(screen_text(&grid), ["c", "d"]);
    assert_eq!(history_text(&grid), ["a", "b"]);
    check_invariants(&grid);
}

#[test]
fn rows_shrink_pushes_top_rows_before_dropping_text_below_the_cursor() {
    let mut grid = grid(5, 4, 10, &["a", "b", "c", "d"]);
    let resized = grid.resize_rows(2, cursor(1, 0));
    assert_eq!(resized.cursor, cursor(0, 0));
    assert_eq!(resized.moved, -1);
    assert_eq!(screen_text(&grid), ["b", "c"]);
    assert_eq!(history_text(&grid), ["a"]);
    check_invariants(&grid);
}

#[test]
fn rows_shrink_drops_blank_rows_below_the_cursor_first() {
    let mut grid = grid(5, 5, 10, &["a", "b", "c"]);
    let resized = grid.resize_rows(2, cursor(1, 0));
    assert_eq!(resized.cursor, cursor(0, 0));
    assert_eq!(resized.moved, -1);
    assert_eq!(screen_text(&grid), ["b", "c"]);
    assert_eq!(history_text(&grid), ["a"]);
    check_invariants(&grid);
}

#[test]
fn rows_shrink_keeps_a_styled_blank_row_below_the_cursor() {
    let mut grid = grid(5, 3, 10, &["a", "b"]);
    let styled = Cell::new(' ', crate::grid::StyleId(1));
    grid.rows[2].fill(0..1, styled);
    let resized = grid.resize_rows(2, cursor(1, 0));
    assert_eq!(resized.cursor, cursor(0, 0));
    assert_eq!(screen_text(&grid), ["b", ""]);
    assert_eq!(grid.rows()[1].cells()[0], styled);
    assert_eq!(history_text(&grid), ["a"]);
    check_invariants(&grid);
}

#[test]
fn rows_shrink_trims_a_blank_row_a_line_wrapped_onto() {
    let mut grid = grid(5, 3, 10, &["abcde+", ""]);
    let _ = grid.resize_rows(1, cursor(0, 4));
    assert_eq!(screen_text(&grid), ["abcde"]);
    assert_eq!(wrapped(&grid), Vec::<u16>::new());
    check_invariants(&grid);
}

#[test]
fn rows_shrink_ends_the_line_at_the_last_kept_row() {
    let mut grid = grid(5, 4, 10, &["abcde+", "fgh"]);
    let _ = grid.resize_rows(1, cursor(0, 0));
    assert_eq!(screen_text(&grid), ["abcde"]);
    assert_eq!(wrapped(&grid), Vec::<u16>::new());
    check_invariants(&grid);
}

#[test]
fn rows_shrink_blanks_the_leading_spacer_of_the_last_kept_row() {
    let mut grid = grid(5, 3, 10, &["abcd>+", "中"]);
    let _ = grid.resize_rows(1, cursor(0, 0));
    assert_eq!(grid.rows()[0].cells()[4].kind(), CellKind::Narrow);
    assert_eq!(wrapped(&grid), Vec::<u16>::new());
    check_invariants(&grid);
}

#[test]
fn rows_grow_pulls_from_history() {
    let mut grid = grid(5, 2, 10, &["a", "b", "c", "d"]);
    let resized = grid.resize_rows(4, cursor(1, 1));
    assert_eq!(resized.cursor, cursor(3, 1));
    assert_eq!(resized.moved, 2);
    assert_eq!(screen_text(&grid), ["a", "b", "c", "d"]);
    assert_eq!(history_text(&grid), Vec::<String>::new());
    check_invariants(&grid);
}

#[test]
fn rows_grow_past_history_appends_blank_rows() {
    let mut grid = grid(5, 2, 10, &["a", "b", "c"]);
    let resized = grid.resize_rows(4, cursor(1, 1));
    assert_eq!(screen_text(&grid), ["a", "b", "c", ""]);
    assert_eq!(resized.cursor, cursor(2, 1));
    assert_eq!(resized.moved, 1);
    check_invariants(&grid);
}

#[test]
fn rows_resize_keeps_numbers() {
    let mut grid = grid(5, 2, 10, &["a", "b", "c"]);
    let p = grid.position_at(Point { row: -1, col: 0 }).unwrap();
    let _ = grid.resize_rows(3, cursor(1, 0));
    assert_eq!(grid.locate(p), Some(Point { row: 0, col: 0 }));
    check_invariants(&grid);
}

#[test]
fn rows_shrink_with_cap_zero_drops_rows() {
    let mut grid = grid(5, 3, 0, &["a", "b", "c"]);
    let _ = grid.resize_rows(1, cursor(2, 1));
    assert_eq!(screen_text(&grid), ["c"]);
    assert_eq!(history_text(&grid), Vec::<String>::new());
    assert_eq!(
        grid.history().live_start(),
        LineOffset { line: 2, offset: 0 }
    );
}

#[test]
fn truncate_clamps_the_cursor_and_blanks_a_split_wide_char() {
    let mut grid = grid(5, 1, 0, &["abc中"]);
    let resized = grid.resize_cols(
        Size::new(4, 1),
        ColumnResize::Truncate,
        cursor(0, 4),
        None,
        &mut Styles::new(),
    );
    assert_eq!(resized.cursor, cursor(0, 3));
    let cell = grid.rows()[0].cells()[3];
    assert_eq!((cell, cell.kind()), (Cell::BLANK, CellKind::Narrow));
    check_invariants(&grid);

    let mut grid = self::grid(4, 1, 0, &["abcd"]);
    let resized = grid.resize_cols(
        Size::new(6, 1),
        ColumnResize::Truncate,
        pending(0, 3),
        None,
        &mut Styles::new(),
    );
    assert_eq!(resized.cursor, cursor(0, 4));
}

#[test]
#[cfg_attr(debug_assertions, should_panic(expected = "needs an empty history"))]
fn truncate_needs_an_empty_history() {
    let mut grid = grid(6, 2, 10, &["abcdef+", "ghijkl", "m"]);
    let _ = grid.resize_cols(
        Size::new(4, 2),
        ColumnResize::Truncate,
        cursor(1, 0),
        None,
        &mut Styles::new(),
    );
}
