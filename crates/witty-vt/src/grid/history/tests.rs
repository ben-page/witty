//! Tests for the scrollback ring.

use super::super::MarkKinds;
use super::super::{Color, ColumnResize, GridCursor, Point, Style, Styles};
use super::*;
use crate::config::Size;
use crate::grid;
use crate::grid::testing::{check_invariants, grid, history_text, row, screen_text};

/// A place on line `line`, counted from 0 as [`Numbered`] numbers lines.
pub(super) fn at(line: u64, offset: u32) -> LineOffset {
    LineOffset {
        line: line + 1,
        offset,
    }
}

/// A history whose pushed rows are given their starts as a grid gives them, but with consecutive line numbers.
struct Numbered {
    history: History,
    /// Where the next pushed row starts: live row 0.
    live: LineOffset,
}

impl Numbered {
    fn new(cap: usize) -> Self {
        Self {
            history: History::new(cap),
            live: at(0, 0),
        }
    }

    fn push(&mut self, mut row: Row) -> Option<Row> {
        row.set_start(self.live);
        self.live = if row.wraps() {
            self.live.after(&row)
        } else {
            at(self.live.line, 0)
        };
        self.history.push(row)
    }

    fn pop_newest(&mut self) -> Option<Row> {
        let row = self.history.pop_newest()?;
        self.live = row.start();
        Some(row)
    }
}

impl std::ops::Deref for Numbered {
    type Target = History;

    fn deref(&self) -> &History {
        &self.history
    }
}

impl std::ops::DerefMut for Numbered {
    fn deref_mut(&mut self) -> &mut History {
        &mut self.history
    }
}

fn texts(history: &History) -> Vec<String> {
    history.iter().map(Row::text).collect()
}

fn history(cap: usize, rows: &[&str]) -> Numbered {
    let mut history = Numbered::new(cap);
    for text in rows {
        history.push(row(5, text));
    }
    history
}

#[test]
fn push_below_the_cap_keeps_every_row() {
    let mut history = Numbered::new(3);
    assert!(history.push(row(5, "a")).is_none());
    assert!(history.push(row(5, "b")).is_none());
    assert_eq!(history.len(), 2);
    assert_eq!(history.get(0).map(Row::text).as_deref(), Some("a"));
    assert_eq!(texts(&history), ["a", "b"]);
}

#[test]
fn push_at_the_cap_returns_the_oldest_for_reuse() {
    let mut history = Numbered::new(2);
    history.push(row(5, "a"));
    history.push(row(5, "b"));
    let evicted = history.push(row(5, "c"));
    assert_eq!(evicted.as_ref().map(Row::text).as_deref(), Some("a"));
    assert_eq!(texts(&history), ["b", "c"]);
}

#[test]
fn cap_zero_returns_the_pushed_row() {
    let mut history = Numbered::new(0);
    let returned = history.push(row(5, "a"));
    assert_eq!(returned.as_ref().map(Row::text).as_deref(), Some("a"));
    assert_eq!(history.len(), 0);
    assert_eq!(history.live, at(1, 0));
}

#[test]
fn capacity_never_exceeds_the_cap() {
    let mut capped = Numbered::new(100);
    for _ in 0..1_000 {
        capped.push(row(5, "x"));
    }
    assert!(capped.rows.capacity() <= 100);
    let mut roomy = Numbered::new(10_000);
    for _ in 0..20 {
        roomy.push(row(5, "x"));
    }
    assert!(
        (20..=32).contains(&roomy.rows.capacity()),
        "{}",
        roomy.rows.capacity()
    );
}

#[test]
fn pushed_rows_are_numbered_from_the_live_line() {
    let history = history(9, &["a", "bcdef+", "gh"]);
    assert_eq!(history.row_start(0), Some(at(0, 0)));
    assert_eq!(history.row_start(1), Some(at(1, 0)));
    assert_eq!(history.row_start(2), Some(at(1, 5)));
    assert_eq!(history.live, at(2, 0));
    assert_eq!(history.row_start(3), None);
}

#[test]
fn a_leading_spacer_is_not_counted() {
    let history = history(9, &["abcd>+", "中"]);
    assert_eq!(history.row_start(1), Some(at(0, 4)));
    assert_eq!(history.get(0).expect("row 0").content_len(), 4);
}

#[test]
fn evicting_a_line_head_keeps_its_offsets() {
    let history = history(2, &["abcde+", "fghij+", "k"]);
    assert_eq!(texts(&history), ["fghij", "k"]);
    assert_eq!(history.row_start(0), Some(at(0, 5)));
    assert_eq!(history.row_start(1), Some(at(0, 10)));
}

#[test]
fn evicting_whole_lines_moves_the_oldest_line() {
    let history = history(1, &["a", "b", "c"]);
    assert_eq!(history.row_start(0), Some(at(2, 0)));
}

#[test]
fn pop_newest_returns_rows_to_the_live_screen() {
    let mut history = history(9, &["a", "bcdef+", "gh"]);
    let mut popped = Vec::new();
    while let Some(row) = history.pop_newest() {
        popped.push((row.text(), history.live));
    }
    let expected = [("gh", at(1, 5)), ("bcdef", at(1, 0)), ("a", at(0, 0))];
    assert_eq!(popped.len(), expected.len());
    for ((text, live), (want_text, want_live)) in popped.iter().zip(expected) {
        assert_eq!((text.as_str(), *live), (want_text, want_live));
    }
    assert!(history.pop_newest().is_none());
}

#[test]
fn clear_gives_the_rings_memory_back() {
    let mut history = history(100, &["a", "b", "c"]);
    assert!(history.rows.capacity() >= 3);
    history.clear();
    assert_eq!(history.rows.capacity(), 0);
}

#[test]
fn clear_forgets_rows_but_not_numbers() {
    let mut history = history(9, &["a", "b", "c"]);
    history.clear();
    assert_eq!(history.len(), 0);
    assert_eq!(history.live, at(3, 0));
    history.push(row(5, "d"));
    assert_eq!(history.row_start(0), Some(at(3, 0)));
}

#[test]
fn find_names_the_row_holding_an_offset() {
    let mut history = history(3, &["abcde+", "fgh", "x"]);
    assert_eq!(history.find(at(0, 7)), Some(1));
    assert_eq!(history.find(at(0, 99)), Some(1));
    assert_eq!(history.find(at(1, 0)), Some(2));
    assert_eq!(history.find(at(2, 0)), None);
    history.push(row(5, "y"));
    assert_eq!(history.find(at(0, 2)), None);
    assert_eq!(history.find(at(0, 7)), Some(0));
}

#[test]
fn rebuild_keeps_the_newest_four_caps_of_rows() {
    let mut history = Numbered::new(1);
    let rows = vec![
        row(2, "ab+"),
        row(2, "cd+"),
        row(2, "ef+"),
        row(2, "gh+"),
        row(2, "i"),
    ];
    let rows = rows.into_iter().zip((0..).step_by(2));
    let rows = rows.map(|(mut row, offset)| {
        row.set_start(at(4, offset));
        row
    });
    let mut gone = Vec::new();
    history.rebuild(rows.collect(), |row| gone.push(row.text()));
    assert_eq!(gone, ["ab"]);
    assert_eq!(texts(&history), ["cd", "ef", "gh", "i"]);
    assert_eq!(history.row_start(0), Some(at(4, 2)));
    assert_eq!(history.row_start(3), Some(at(4, 8)));
}

#[test]
fn push_screen_pushes_rows_up_to_the_last_non_blank() {
    let mut grid = grid(5, 4, 10, &["a", "", "b", ""]);
    grid.push_screen(Cell::BLANK);
    assert_eq!(history_text(&grid), ["a", "", "b"]);
    assert_eq!(screen_text(&grid), ["", "", "", ""]);
    assert_eq!(grid.start_of(0), grid::testing::at(3, 0));
}

#[test]
fn push_screen_keeps_a_marked_row_below_the_text() {
    let mut grid = grid(5, 3, 10, &["a"]);
    grid.rows[2].set_marks(MarkKinds::PROMPT);
    grid.push_screen(Cell::BLANK);
    assert_eq!(history_text(&grid), ["a", "", ""]);
    assert_eq!(
        grid.history().get(2).map(Row::marks),
        Some(MarkKinds::PROMPT)
    );
}

#[test]
fn push_screen_of_a_blank_screen_pushes_nothing() {
    let mut grid = grid(5, 2, 10, &[]);
    grid.push_screen(Cell::BLANK);
    assert!(grid.history().is_empty());
    assert_eq!(grid.start_of(0), grid::testing::at(0, 0));
}

#[test]
fn push_screen_keeps_a_wrapped_line_whole() {
    let mut grid = grid(5, 3, 10, &["abcde+", "fg", ""]);
    grid.push_screen(Cell::BLANK);
    assert_eq!(history_text(&grid), ["abcde", "fg"]);
    assert!(grid.history().get(0).is_some_and(Row::wraps));
    assert_eq!(grid.history().row_start(1), Some(grid::testing::at(0, 5)));
}

#[test]
fn push_screen_fills_with_the_blank_cell() {
    let mut styles = Styles::new();
    let blue = styles.intern(&Style {
        bg: Color::Indexed(4),
        ..Style::default()
    });
    let blank = Cell::new(' ', blue);
    let mut grid = grid(5, 3, 10, &["a", "b"]);
    grid.push_screen(blank);
    assert!(
        grid.rows()
            .iter()
            .all(|row| row.cells().iter().all(|cell| *cell == blank))
    );
}

fn blank_row() -> Row {
    Row::new(5, Cell::BLANK)
}

#[test]
fn is_blank_accepts_a_default_row() {
    assert!(blank_row().is_blank());
}

#[test]
fn is_blank_rejects_text() {
    assert!(!row(5, "a").is_blank());
}

#[test]
fn is_blank_rejects_a_styled_cell() {
    let mut styles = Styles::new();
    let blue = styles.intern(&Style {
        bg: Color::Indexed(4),
        ..Style::default()
    });
    let mut tinted = blank_row();
    tinted.put(2, Cell::new(' ', blue));
    assert!(!tinted.is_blank());
}

#[test]
fn is_blank_rejects_a_zero_width_mark() {
    let mut marked = blank_row();
    assert!(marked.push_zero_width(1, '\u{301}'));
    assert!(!marked.is_blank());
}

#[test]
fn is_blank_rejects_shell_marks() {
    let mut marked = blank_row();
    marked.set_marks(MarkKinds::PROMPT);
    assert!(!marked.is_blank());
}

#[test]
fn is_blank_rejects_an_exit_status() {
    let mut status = blank_row();
    status.set_exit_status(Some(0));
    assert!(!status.is_blank());
}

#[test]
fn is_blank_rejects_a_wrapping_row() {
    let mut wrapping = blank_row();
    wrapping.set_wraps(true);
    assert!(!wrapping.is_blank());
}

mod positions;
