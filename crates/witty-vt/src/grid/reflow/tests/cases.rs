//! A skipping reflow against the full rewrap, over the edge cases.

use super::*;

/// A grid to reflow, built at some width, and its cursor.
pub(super) struct Case {
    pub(super) name: &'static str,
    pub(super) build: fn() -> (Grid, GridCursor),
}

/// Grids at the edges of what a moved line must match: wide characters at the edge, lines exactly as wide as a new
/// width with and without a wrap flag, a cursor with a pending wrap, shell marks, zero-width text, tab starts, a
/// styled blank past the text, a history at its cap, an oldest held row whose line's start was evicted, blank rows
/// below the text and text below a cursor on the top row.
pub(super) const CASES: &[Case] = &[
    Case {
        name: "text from elsewhere",
        build: || {
            let mut grid = grid(6, 3, 10, &["ab", "cdefgh+", "ij"]);
            grid.rows[0].set_elsewhere(true);
            grid.rows[1].set_elsewhere(true);
            (grid, cursor(2, 1))
        },
    },
    Case {
        name: "a failed command on wrapped rows",
        build: || {
            let mut grid = grid(6, 4, 10, &["ab", "cdefgh+", "ij", "kl"]);
            let failed = CommandRow::LINE | CommandRow::FAILED;
            grid.rows[1].set_command(failed | CommandRow::FIRST);
            grid.rows[2].set_command(failed);
            (grid, cursor(3, 1))
        },
    },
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
        name: "blank rows below the text",
        build: || (grid(10, 5, 10, &["ab", "cdefghij", "kl"]), cursor(2, 1)),
    },
    Case {
        name: "text below a cursor on the top row",
        build: || {
            (
                grid(10, 3, 10, &["ab", "cdefghij", "klmnopqr", "s"]),
                cursor(0, 1),
            )
        },
    },
    Case {
        name: "an empty grid",
        build: || (grid(5, 2, 10, &[]), cursor(0, 0)),
    },
];

/// The columns and rows to resize `grid` to: 1 to 12 columns, at its own height and three rows taller.
pub(super) fn targets(grid: &Grid) -> impl Iterator<Item = (u16, u16)> + use<> {
    let rows = grid.size().rows();
    (1..=12).flat_map(move |cols| [(cols, rows), (cols, rows + 3)])
}

#[test]
fn a_skipping_reflow_equals_the_full_rewrap() {
    for case in CASES {
        let (grid, at) = (case.build)();
        check_invariants(&grid);
        let from = grid.size().cols();
        for (to, rows) in targets(&grid).filter(|&(to, _)| to != from) {
            let (to, from) = (Size::new(to, rows), Size::new(from, rows));
            let styles = &mut Styles::new();
            let name = format!("{}, {:?}", case.name, grid.size());
            let (narrowed, at) =
                check_reflow_against_full_rewrap(&grid, styles, to, at, None, &name);
            let back = format!("{name}, then {to:?}");
            let (widened, at) =
                check_reflow_against_full_rewrap(&narrowed, styles, from, at, None, &back);
            let again = format!("{back}, then {from:?}");
            let _ = check_reflow_against_full_rewrap(&widened, styles, to, at, None, &again);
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
