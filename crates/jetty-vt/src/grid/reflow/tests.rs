//! Tests for resizing a grid.

use super::super::{Cell, CellKind, LineOffset, MarkKinds, Point};
use super::*;
use crate::config::Size;
use crate::grid::History;
use crate::grid::testing::{
    check_invariants, check_reflow_against_full_rewrap, grid, history_text, row, screen_text,
    wrapped,
};

fn cursor(row: u16, col: u16) -> GridCursor {
    GridCursor {
        row,
        col,
        pending_wrap: false,
    }
}

fn pending(row: u16, col: u16) -> GridCursor {
    GridCursor {
        pending_wrap: true,
        ..cursor(row, col)
    }
}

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
    let cursor_after =
        grid.resize_cols(4, ColumnResize::Truncate, cursor(0, 4), &mut Styles::new());
    assert_eq!(cursor_after, cursor(0, 3));
    let cell = grid.rows()[0].cells()[3];
    assert_eq!((cell, cell.kind()), (Cell::BLANK, CellKind::Narrow));
    check_invariants(&grid);

    let mut grid = self::grid(4, 1, 0, &["abcd"]);
    let cursor_after =
        grid.resize_cols(6, ColumnResize::Truncate, pending(0, 3), &mut Styles::new());
    assert_eq!(cursor_after, cursor(0, 4));
}

#[test]
#[cfg_attr(debug_assertions, should_panic(expected = "needs an empty history"))]
fn truncate_needs_an_empty_history() {
    let mut grid = grid(6, 2, 10, &["abcdef+", "ghijkl", "m"]);
    let _ = grid.resize_cols(4, ColumnResize::Truncate, cursor(1, 0), &mut Styles::new());
}

fn reflow(grid: &mut Grid, cols: u16, at: GridCursor) -> GridCursor {
    let cursor = grid.resize_cols(cols, ColumnResize::Reflow, at, &mut Styles::new());
    check_invariants(grid);
    cursor
}

fn at(line: u64, offset: u32) -> LineOffset {
    LineOffset { line, offset }
}

#[test]
fn shrink_rewraps_a_long_line() {
    let mut grid = grid(10, 3, 10, &["abcdefgh"]);
    let after = reflow(&mut grid, 5, cursor(0, 8));
    assert_eq!(screen_text(&grid), ["abcde", "fgh", ""]);
    assert_eq!(wrapped(&grid), [0]);
    assert_eq!(after, cursor(1, 3));
}

#[test]
fn grow_joins_soft_wrapped_rows() {
    let mut grid = grid(5, 3, 10, &["abcde+", "fgh"]);
    let after = reflow(&mut grid, 10, cursor(1, 3));
    assert_eq!(screen_text(&grid), ["abcdefgh", "", ""]);
    assert_eq!(wrapped(&grid), Vec::<u16>::new());
    assert_eq!(after, cursor(0, 8));
}

#[test]
fn hard_breaks_stay() {
    let mut grid = grid(5, 3, 10, &["abc", "def"]);
    let after = reflow(&mut grid, 10, cursor(1, 3));
    assert_eq!(screen_text(&grid), ["abc", "def", ""]);
    assert_eq!(after, cursor(1, 3));
}

#[test]
fn trailing_blanks_are_not_wrapped() {
    let mut grid = grid(10, 2, 10, &["ab"]);
    reflow(&mut grid, 3, cursor(1, 0));
    assert_eq!(screen_text(&grid), ["ab", ""]);
    assert_eq!(wrapped(&grid), Vec::<u16>::new());
}

#[test]
fn interior_blanks_are_kept() {
    let mut grid = grid(10, 3, 10, &["a   b"]);
    reflow(&mut grid, 2, cursor(0, 5));
    assert_eq!(screen_text(&grid), ["a", "", "b"]);
    assert_eq!(wrapped(&grid), [0, 1]);
}

#[test]
fn a_wide_char_moves_whole() {
    let mut grid = grid(6, 3, 10, &["ab中cd"]);
    let after = reflow(&mut grid, 3, pending(0, 5));
    assert_eq!(screen_text(&grid), ["ab", "中c", "d"]);
    let kind = |row: usize, col: usize| grid.rows()[row].cells()[col].kind();
    assert_eq!(kind(0, 2), CellKind::LeadingSpacer);
    assert_eq!(kind(1, 0), CellKind::Wide);
    assert_eq!(after, cursor(2, 1));
}

#[test]
fn a_leading_spacer_made_by_a_reflow_takes_the_style_print_gives() {
    use crate::Terminal;
    use crate::config::Config;
    use crate::event::Discard;
    let now = std::time::Instant::now();
    // The spacer a print leaves takes the pen's background only (#375).
    for input in ["abcdefgh\x1b[1m中\x1b[m", "abcdefgh\x1b[1;31;44m中\x1b[m"] {
        let mut resized = Terminal::new(Config::new(Size::new(10, 4)));
        resized.feed(input.as_bytes(), now, &mut Discard);
        resized.resize(Size::new(9, 4));
        let mut printed = Terminal::new(Config::new(Size::new(9, 4)));
        printed.feed(input.as_bytes(), now, &mut Discard);
        let spacer = |t: &Terminal| {
            let cell = t.grid().rows()[0].cells()[8];
            (cell.kind(), *t.styles().get(cell.style()))
        };
        assert_eq!(spacer(&printed).0, CellKind::LeadingSpacer, "{input:?}");
        assert_eq!(spacer(&resized), spacer(&printed), "{input:?}");
    }
}

#[test]
fn leading_spacers_are_dropped_when_joining() {
    let mut grid = grid(5, 2, 10, &["abcd>+", "中"]);
    let after = reflow(&mut grid, 10, cursor(1, 2));
    assert_eq!(screen_text(&grid), ["abcd中", ""]);
    assert_eq!(grid.rows()[0].cells()[4].kind(), CellKind::Wide);
    assert_eq!(after, cursor(0, 6));
}

#[test]
fn zero_width_marks_move_with_their_cells() {
    let mut grid = grid(4, 3, 10, &["abce\u{301}+", "f"]);
    reflow(&mut grid, 2, cursor(1, 1));
    assert_eq!(screen_text(&grid), ["ab", "ce", "f"]);
    assert_eq!(grid.rows()[1].zero_width(1), "\u{301}");
}

#[test]
fn a_blank_carrying_a_mark_is_not_trailing() {
    let mut grid = grid(4, 2, 10, &["a \u{301}", "b"]);
    reflow(&mut grid, 3, cursor(0, 0));
    assert_eq!(grid.rows()[0].zero_width(1), "\u{301}");
}

#[test]
fn the_last_kept_row_does_not_wrap() {
    let mut grid = grid(10, 2, 10, &["abcdefghij"]);
    reflow(&mut grid, 3, cursor(0, 0));
    assert_eq!(screen_text(&grid), ["abc", "def"]);
    assert!(!grid.rows()[1].wraps());
    check_invariants(&grid);
}

#[test]
fn the_last_kept_row_blanks_a_leading_spacer() {
    let mut grid = grid(6, 2, 10, &["x", "abcd中"]);
    reflow(&mut grid, 5, cursor(0, 0));
    assert_eq!(screen_text(&grid), ["x", "abcd"]);
    assert_eq!(grid.rows()[1].cells()[4].kind(), CellKind::Narrow);
    assert_eq!(wrapped(&grid), Vec::<u16>::new());
}

#[test]
fn shell_marks_move_with_their_first_cell() {
    let mut grid = grid(6, 3, 10, &["ab", "cdefgh"]);
    grid.rows[1].set_marks(MarkKinds::PROMPT | MarkKinds::COMMAND_END);
    grid.rows[1].set_exit_status(Some(2));
    reflow(&mut grid, 3, cursor(2, 0));
    let rows = grid.rows();
    assert_eq!(history_text(&grid), ["ab"]);
    assert_eq!(rows[0].text(), "cde");
    assert_eq!(rows[0].marks(), MarkKinds::PROMPT | MarkKinds::COMMAND_END);
    assert_eq!(rows[0].exit_status(), Some(2));
    assert_eq!(rows[1].text(), "fgh");
    assert_eq!(rows[1].marks(), MarkKinds::empty());
    assert_eq!(rows[1].exit_status(), None);
}

#[test]
fn the_cursor_after_the_last_char_becomes_a_pending_wrap() {
    let mut grid = grid(10, 1, 10, &["abcde"]);
    assert_eq!(reflow(&mut grid, 5, cursor(0, 5)), pending(0, 4));
}

#[test]
fn a_pending_wrap_moves_after_its_char() {
    let mut grid = grid(5, 1, 10, &["abcde"]);
    assert_eq!(reflow(&mut grid, 10, pending(0, 4)), cursor(0, 5));
}

#[test]
fn a_cursor_in_blank_space_is_clamped() {
    let mut grid = grid(10, 1, 10, &["ab"]);
    assert_eq!(reflow(&mut grid, 5, cursor(0, 8)), cursor(0, 4));
}

#[test]
fn the_screen_top_keeps_its_text() {
    let mut grid = grid(5, 2, 10, &["a", "bcdef+", "gh"]);
    let after = reflow(&mut grid, 10, cursor(1, 2));
    assert_eq!(history_text(&grid), ["a"]);
    assert_eq!(screen_text(&grid), ["bcdefgh", ""]);
    assert_eq!(after, cursor(0, 7));
}

#[test]
fn overflow_pushes_into_history() {
    let mut grid = grid(10, 2, 10, &["0123456789", "ab"]);
    let after = reflow(&mut grid, 5, cursor(1, 2));
    assert_eq!(history_text(&grid), ["01234"]);
    assert_eq!(screen_text(&grid), ["56789", "ab"]);
    assert_eq!(after, cursor(1, 2));
}

#[test]
fn blank_rows_below_the_cursor_are_not_content() {
    let mut grid = grid(5, 4, 10, &["abcde+", "fgh"]);
    let after = reflow(&mut grid, 4, cursor(1, 3));
    assert_eq!(history_text(&grid), Vec::<String>::new());
    assert_eq!(screen_text(&grid), ["abcd", "efgh", "", ""]);
    assert_eq!(after, pending(1, 3));
}

#[test]
fn history_is_reflowed() {
    let mut grid = grid(5, 2, 10, &["abcde+", "fgh", "x", "y"]);
    reflow(&mut grid, 10, cursor(1, 1));
    assert_eq!(history_text(&grid), ["abcdefgh"]);
    assert_eq!(screen_text(&grid), ["x", "y"]);
}

/// A history of two rows at its cap of 2, each a line of 10 characters, under a one-row screen.
fn full_history() -> Grid {
    grid(10, 1, 2, &["abcdefghij", "klmnopqrst", "u"])
}

/// A reflow keeps every row it produced, over the cap, up to `History::REFLOW_CAP_MULTIPLE` caps.
#[test]
fn reflow_respects_the_history_cap() {
    let mut grid = grid(10, 1, 2, &["abcdefghij", "k"]);
    reflow(&mut grid, 2, cursor(0, 1));
    assert_eq!(history_text(&grid), ["ab", "cd", "ef", "gh", "ij"]);
    assert_eq!(grid.history().row_start(0), Some(at(0, 0)));
    assert_eq!(screen_text(&grid), ["k"]);
}

#[test]
fn narrowing_then_widening_a_full_history_loses_nothing() {
    let mut grid = full_history();
    let d = Point { row: -2, col: 3 };
    let held = grid.position_at(d).unwrap();
    reflow(&mut grid, 5, cursor(0, 1));
    assert_eq!(history_text(&grid), ["abcde", "fghij", "klmno", "pqrst"]);
    assert_eq!(grid.locate(held), Some(Point { row: -4, col: 3 }));
    reflow(&mut grid, 10, cursor(0, 1));
    assert_eq!(history_text(&grid), ["abcdefghij", "klmnopqrst"]);
    assert_eq!(screen_text(&grid), ["u"]);
    assert_eq!(
        grid.locate(held),
        Some(d),
        "a held position should come back to its cell"
    );
    assert_eq!(grid.position_at(d), Some(held));
}

#[test]
fn a_push_while_over_the_cap_evicts_one_row() {
    let mut grid = full_history();
    reflow(&mut grid, 5, cursor(0, 1));
    grid.scroll_up(0..=0, 1, Cell::BLANK);
    check_invariants(&grid);
    assert_eq!(history_text(&grid), ["fghij", "klmno", "pqrst", "u"]);

    // Several rows at once (ED 2 pushes the screen): each evicts one.
    let mut grid =
        crate::grid::testing::grid(10, 3, 2, &["abcdefghij", "klmnopqrst", "u", "v", "w"]);
    reflow(&mut grid, 5, cursor(2, 1));
    assert_eq!(history_text(&grid), ["abcde", "fghij", "klmno", "pqrst"]);
    grid.push_screen(Cell::BLANK);
    check_invariants(&grid);
    assert_eq!(history_text(&grid), ["pqrst", "u", "v", "w"]);

    // A scroll of several rows: the excess neither grows nor is trimmed.
    for (at, text) in ["x", "y", "z"].into_iter().enumerate() {
        grid.rows[at] = row(5, text);
    }
    grid.scroll_up(0..=2, 3, Cell::BLANK);
    check_invariants(&grid);
    assert_eq!(history_text(&grid), ["w", "x", "y", "z"]);
}

#[test]
fn a_reflow_keeps_at_most_four_caps() {
    assert_eq!(History::REFLOW_CAP_MULTIPLE, 4);
    // Narrowing by more than four times: the newest four caps are kept.
    let mut grid = grid(10, 1, 2, &["abcdefghij", "k"]);
    reflow(&mut grid, 1, cursor(0, 0));
    assert_eq!(
        history_text(&grid),
        ["c", "d", "e", "f", "g", "h", "i", "j"]
    );
    assert_eq!(grid.history().row_start(0), Some(at(0, 2)));
    assert_eq!(screen_text(&grid), ["k"]);

    // Two narrowings in a row: the second counts from the cap, not from what the first kept.
    let mut grid = full_history();
    reflow(&mut grid, 5, cursor(0, 1));
    assert_eq!(grid.history().len(), 4);
    reflow(&mut grid, 2, cursor(0, 1));
    assert_eq!(
        history_text(&grid),
        ["ef", "gh", "ij", "kl", "mn", "op", "qr", "st"]
    );
    reflow(&mut grid, 10, cursor(0, 1));
    assert_eq!(history_text(&grid), ["efghij", "klmnopqrst"]);
    assert_eq!(grid.history().row_start(0), Some(at(0, 4)));
}

#[test]
fn a_reflow_under_a_cap_of_zero_keeps_nothing() {
    let mut grid = grid(10, 2, 0, &["abcdefghij", "k"]);
    reflow(&mut grid, 2, cursor(1, 0));
    assert_eq!(history_text(&grid), Vec::<String>::new());
    assert_eq!(screen_text(&grid), ["ij", "k"]);
    assert_eq!(grid.history().live_start(), at(0, 8));
    grid.scroll_up(0..=1, 1, Cell::BLANK);
    check_invariants(&grid);
    assert_eq!(history_text(&grid), Vec::<String>::new());
}

#[test]
fn a_held_row_costs_the_bytes_the_multiple_assumes() {
    // A held row beyond its cells: its slot in the ring, and at most one line-index entry (when it is a line
    // alone). A row with no zero-width text and no exit status allocates nothing else; the allocator's overhead on
    // its cell buffer is not counted here (see `History::HEADER_BYTES_PER_ROW`).
    let per_row = History::HEADER_BYTES_PER_ROW;
    assert_eq!(per_row, 48, "a held row's header");
    // `scrollback_lines` allows up to 1,000,000 (docs/user/settings.md); the multiple holds while its headers fit
    // in 256 MiB.
    let worst = History::REFLOW_CAP_MULTIPLE * 1_000_000 * per_row;
    assert!(
        worst <= 256 << 20,
        "{worst} bytes of headers pass 256 MiB: the reflow cap multiple must become 2"
    );

    // Measured: a history at four caps whose every row is a line alone, made by pushes after the reflow. The cap is
    // not a power of two, so an index that grew by doubling would hold more than one entry a row.
    let cap = 300;
    let line = "x".repeat(4);
    let text: Vec<&str> = std::iter::repeat_n(line.as_str(), cap + 1).collect();
    let mut grid = grid(4, 1, cap, &text);
    reflow(&mut grid, 1, cursor(0, 0));
    assert_eq!(grid.history().len(), 4 * cap);
    for _ in 0..4 * cap {
        grid.rows[0] = row(1, "y");
        grid.scroll_up(0..=0, 1, Cell::BLANK);
    }
    check_invariants(&grid);
    let held = grid.history().len();
    assert_eq!(held, 4 * cap);
    assert!(history_text(&grid).iter().all(|text| text == "y"));
    let bytes = grid.history().header_bytes();
    assert!(
        bytes <= held * (per_row + size_of::<u64>()),
        "{held} rows, each a line alone, hold {bytes} bytes of headers: over {per_row} a row and the index's slack"
    );
    assert_eq!(
        bytes,
        held * per_row,
        "over the cap, the ring and the line index should hold exactly {per_row} bytes a row"
    );
}

/// Widening back gives the ring's extra slots back: it holds no more than the larger of its cap and its rows.
#[test]
fn widening_back_gives_back_the_excess_slots() {
    let mut grid = full_history();
    reflow(&mut grid, 5, cursor(0, 0));
    assert_eq!(grid.history().len(), 4);
    reflow(&mut grid, 10, cursor(0, 0));
    assert_eq!(grid.history().len(), 2);
    let slots = grid.history().slots();
    assert!(slots <= 2, "the ring keeps {slots} slots for 2 rows");
}

#[test]
fn positions_survive_reflow() {
    let mut grid = grid(10, 3, 10, &["abcdefgh", "xy"]);
    let h = grid.position_at(Point { row: 0, col: 7 }).unwrap();
    let y = grid.position_at(Point { row: 1, col: 1 }).unwrap();
    reflow(&mut grid, 3, cursor(1, 2));
    assert_eq!(history_text(&grid), ["abc"]);
    assert_eq!(screen_text(&grid), ["def", "gh", "xy"]);
    assert_eq!(grid.locate(h), Some(Point { row: 1, col: 1 }));
    assert_eq!(grid.locate(y), Some(Point { row: 2, col: 1 }));
    reflow(&mut grid, 10, cursor(2, 1));
    assert_eq!(grid.locate(h), Some(Point { row: 0, col: 7 }));
    assert_eq!(grid.locate(y), Some(Point { row: 1, col: 1 }));
}

#[test]
fn one_column_round_trip_keeps_pairs_valid() {
    let mut grid = grid(4, 2, 10, &["a中e\u{301}"]);
    reflow(&mut grid, 1, pending(0, 3));
    let first = history_text(&grid)
        .into_iter()
        .chain(screen_text(&grid))
        .next();
    assert_eq!(first.as_deref(), Some("a"));
    let text: Vec<String> = history_text(&grid)
        .into_iter()
        .chain(screen_text(&grid))
        .collect();
    assert_eq!(text, ["a", "", "", "e"]);
    reflow(&mut grid, 4, cursor(0, 0));
    assert_eq!(screen_text(&grid), ["a  e", ""]);
}

#[test]
fn reflow_of_a_megabyte_line_keeps_the_held_tail() {
    const LEN: usize = 1_048_576;
    let mut grid = Grid::new(Size::new(100, 2), 10_000);
    let rows = LEN.div_ceil(100);
    for index in 0..rows {
        if index >= 2 {
            // The row moved up continues on the row that opened.
            grid.scroll_up_continuing(0..=1, Cell::BLANK);
        }
        let wraps = if index + 1 == rows { "" } else { "+" };
        grid.rows[index.min(1)] = row(100, &format!("{}{wraps}", "x".repeat(100)));
    }
    let before = grid.position_at(Point { row: 1, col: 3 }).unwrap();
    let after = reflow(&mut grid, 50, cursor(1, 3));
    // Every row the narrowing produced, under four caps: two for each of the 10,000 held rows, and two of the four
    // the screen's 176 characters make (the other two are on screen).
    assert_eq!(grid.history().len(), 20_002);
    let mut previous = grid.history().row_start(0).unwrap();
    for index in 1..grid.history().len() {
        let start = grid.history().row_start(index).unwrap();
        assert_eq!((start.line, start.offset - previous.offset), (0, 50));
        previous = start;
    }
    let full = "x".repeat(50);
    assert!(grid.history().iter().all(|r| r.wraps() && r.text() == full));
    assert_eq!(grid.history().live_start().offset, previous.offset + 50);
    let point = grid.locate(before).unwrap();
    assert_eq!(grid.position_at(point), Some(before));
    assert_eq!(i64::from(after.row), point.row);
}

/// A grid to reflow, built at some width, and its cursor.
struct Case {
    name: &'static str,
    build: fn() -> (Grid, GridCursor),
}

/// Grids at the edges of what a moved line must match: wide characters at the edge, lines exactly as wide as a new
/// width with and without a wrap flag, a cursor with a pending wrap, shell marks, zero-width text, tab starts, a
/// styled blank past the text, a history at its cap and an oldest held row whose line's start was evicted.
const CASES: &[Case] = &[
    Case {
        name: "short lines",
        build: || {
            (
                grid(10, 3, 10, &["ab", "cdef", "g", "hijkl", "m"]),
                cursor(2, 1),
            )
        },
    },
    Case {
        name: "lines exactly the width, unwrapped",
        build: || {
            (
                grid(5, 3, 10, &["abcde", "fghij", "k", "lmnop"]),
                cursor(2, 4),
            )
        },
    },
    Case {
        name: "lines exactly the width, wrapped",
        build: || {
            (
                grid(5, 3, 10, &["abcde+", "fghij", "klmno+", "p"]),
                cursor(2, 1),
            )
        },
    },
    Case {
        name: "wide characters at the edge",
        build: || {
            (
                grid(6, 3, 10, &["abcd中", "ab中", "中中中", "a中b", "x"]),
                cursor(2, 1),
            )
        },
    },
    Case {
        name: "a wide character after a leading spacer",
        build: || (grid(5, 3, 10, &["abcd>+", "中e", "f"]), cursor(2, 1)),
    },
    Case {
        name: "the cursor's line with a pending wrap",
        build: || (grid(5, 2, 10, &["ab", "cdefg"]), pending(1, 4)),
    },
    Case {
        name: "the cursor's wrapped line with a pending wrap",
        build: || (grid(4, 3, 10, &["ab", "cdef+", "ghij"]), pending(2, 3)),
    },
    Case {
        name: "the cursor past the text",
        build: || (grid(10, 2, 10, &["ab", "cd"]), cursor(1, 8)),
    },
    Case {
        name: "shell marks and zero-width text",
        build: || {
            let mut grid = grid(
                6,
                6,
                10,
                &["ab", "c\u{301}d", "e中\u{301}", "", "fghij\u{301}", "k"],
            );
            grid.rows[0].set_marks(MarkKinds::PROMPT);
            grid.rows[1].set_marks(MarkKinds::OUTPUT | MarkKinds::COMMAND_END);
            grid.rows[1].set_exit_status(Some(3));
            grid.rows[3].set_marks(MarkKinds::INPUT);
            grid.rows[4].set_exit_status(Some(0));
            let pushed = grid.resize_rows(2, cursor(5, 1));
            assert_eq!(pushed.moved, -4, "four rows should go to history");
            (grid, pushed.cursor)
        },
    },
    Case {
        name: "tab starts",
        build: || {
            let mut grid = grid(8, 4, 10, &["a", "b c", "d", "e"]);
            grid.rows[0].set_tab_start(3);
            grid.rows[1].set_tab_start(1);
            let pushed = grid.resize_rows(2, cursor(3, 1));
            (grid, pushed.cursor)
        },
    },
    Case {
        name: "a styled blank past the text",
        build: || {
            let mut grid = grid(10, 2, 10, &["ab", "c"]);
            grid.rows[0].fill(7..8, Cell::new(' ', crate::grid::StyleId(1)));
            (grid, cursor(1, 1))
        },
    },
    Case {
        name: "a spacer without its head, and a spacer in another style than its head",
        build: || {
            let mut grid = grid(6, 4, 10, &["a", "中", "a", "中"]);
            let spacer = Cell::BLANK.with_kind(CellKind::Spacer);
            let styled = Cell::new(' ', crate::grid::StyleId(1)).with_kind(CellKind::Spacer);
            for row in [0, 2] {
                grid.rows[row].put(1, spacer);
                grid.rows[row].put(2, Cell::new('b', crate::grid::StyleId::DEFAULT));
            }
            for row in [1, 3] {
                grid.rows[row].put(1, styled);
            }
            let pushed = grid.resize_rows(2, cursor(3, 1));
            (grid, pushed.cursor)
        },
    },
    Case {
        name: "a history at its cap",
        build: || {
            let text = ["ab", "cdefg+", "hi", "jk", "lmnop+", "q", "r"];
            (grid(5, 2, 3, &text), cursor(1, 1))
        },
    },
    Case {
        name: "the oldest held row continues an evicted line",
        build: || {
            (
                grid(5, 1, 1, &["abcde+", "fghij+", "klm", "x"]),
                cursor(0, 1),
            )
        },
    },
    Case {
        name: "the oldest held rows continue an evicted line",
        build: || {
            (
                grid(5, 1, 2, &["abcde+", "fghij+", "klmno+", "pq", "x"]),
                cursor(0, 1),
            )
        },
    },
    Case {
        name: "a wrapped line at the bottom of the screen",
        build: || (grid(5, 3, 10, &["a", "bcdef+", "gh"]), cursor(2, 2)),
    },
    Case {
        name: "an empty grid",
        build: || (grid(5, 2, 10, &[]), cursor(0, 0)),
    },
];

#[test]
fn a_skipping_reflow_equals_the_full_rewrap() {
    for case in CASES {
        let (grid, at) = (case.build)();
        check_invariants(&grid);
        let from = grid.size().cols();
        for to in (1..=12).filter(|&to| to != from) {
            let styles = &mut Styles::new();
            let name = format!("{}, {from} columns", case.name);
            let (narrowed, at) = check_reflow_against_full_rewrap(&grid, styles, to, at, &name);
            let back = format!("{name}, then {to}");
            let (widened, at) =
                check_reflow_against_full_rewrap(&narrowed, styles, from, at, &back);
            let again = format!("{back}, then {from}");
            let _ = check_reflow_against_full_rewrap(&widened, styles, to, at, &again);
        }
    }
}

#[test]
fn a_line_that_fits_both_widths_keeps_its_row() {
    let mut grid = grid(10, 2, 10, &["ab", "cdefghij", "k", "l", "m"]);
    let buffers = |grid: &Grid| -> Vec<*const Cell> {
        grid.history()
            .iter()
            .map(|row| row.cells().as_ptr())
            .collect()
    };
    let before = buffers(&grid);
    reflow(&mut grid, 4, cursor(1, 1));
    assert_eq!(history_text(&grid), ["ab", "cdef", "ghij", "k"]);
    let after = buffers(&grid);
    assert_eq!(
        [after[0], after[3]],
        [before[0], before[2]],
        "the lines that fit should keep their rows"
    );
}
