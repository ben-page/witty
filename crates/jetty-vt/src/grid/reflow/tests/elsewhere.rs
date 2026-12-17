//! A flag follows every piece of the input row.
use super::*;

#[test]
fn only_rows_receiving_flagged_cells_are_flagged() {
    for (cols, flagged, expected) in [
        (
            3,
            1,
            vec![("ab", false), ("cde", true), ("fgh", true), ("ij", false)],
        ),
        (10, 1, vec![("ab", false), ("cdefghij", true)]),
        (4, 2, vec![("ab", false), ("cdef", false), ("ghij", true)]),
    ] {
        let mut grid = grid(6, 4, 10, &["ab", "cdefgh+", "ij"]);
        grid.rows[flagged].set_elsewhere(true);
        reflow(&mut grid, cols, cursor(2, 1));
        for (row, (text, flag)) in grid.rows.iter().zip(expected) {
            assert_eq!(row.text(), text);
            assert_eq!(row.is_elsewhere(), flag, "{text}");
        }
    }
}

#[test]
fn a_flagged_blank_row_stays_blank_and_flagged() {
    let mut grid = grid(6, 4, 10, &["ab", "", "cd", ""]);
    for i in [1, 3] {
        grid.rows[i].set_elsewhere(true);
    }
    reflow(&mut grid, 3, cursor(2, 1));
    for i in [1, 3] {
        assert!(grid.rows[i].is_blank());
        assert!(grid.rows[i].is_elsewhere(), "row {i}");
    }
}
