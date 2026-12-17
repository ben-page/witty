//! How a reflow treats the history cap.

use super::*;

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
