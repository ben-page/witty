//! The saved cursor through a reflow, over the edge cases.

use super::cases::CASES;
use super::*;

/// Every place a saved cursor can have on `grid`.
fn places(grid: &Grid) -> Vec<GridCursor> {
    let size = grid.size();
    (0..size.rows())
        .flat_map(|row| {
            (0..size.cols())
                .map(move |col| cursor(row, col))
                .chain([pending(row, size.cols() - 1)])
        })
        .collect()
}

#[test]
fn a_saved_place_never_moves_text() {
    for case in CASES {
        let (grid, at) = (case.build)();
        for to in 1..=12 {
            let resize = |saved| {
                let mut grid = grid.clone();
                let styles = &mut Styles::new();
                let resized = grid.resize_cols(to, ColumnResize::Reflow, at, saved, styles);
                (grid, resized.cursor)
            };
            let (expected, expected_cursor) = resize(None);
            for saved in places(&grid) {
                let name = format!("{}, reflowed to {to} with {saved:?}", case.name);
                let (reflowed, cursor) = resize(Some(saved));
                assert_eq!(cursor, expected_cursor, "{name}: the cursor differs");
                check_same_grid(&reflowed, &expected, &name);
            }
        }
    }
}

#[test]
fn a_saved_place_equal_to_the_cursor_stays_equal() {
    for case in CASES {
        let (grid, at) = (case.build)();
        for to in 1..=12 {
            let mut grid = grid.clone();
            let styles = &mut Styles::new();
            let resized = grid.resize_cols(to, ColumnResize::Reflow, at, Some(at), styles);
            assert_eq!(
                resized.saved,
                Some(resized.cursor.into()),
                "{}, reflowed to {to}",
                case.name
            );
        }
    }
}
