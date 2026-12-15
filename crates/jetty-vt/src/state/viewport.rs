//! `Viewport`: which rows of the active screen the host is showing, scrolled back into history or live.

use crate::grid::{Grid, LineOffset, Point, Row};

/// The scrolled-back view, anchored to the text at its top row so that it stays on that text while output
/// arrives.
#[derive(Debug, Default)]
pub(crate) struct Viewport {
    /// The text at the top row of the view; `None` follows the live screen.
    top: Option<Anchor>,
    /// The start of the history row at the top of the view at the last damage report.
    shown: Option<LineOffset>,
}

/// Where the top row of the view starts, with how many rows into history that text was when it was last located.
///
/// Locating the text is a history lookup; the offset found is kept until the history changes. Every `&mut` path of
/// `Terminal` that can change the history locates it again ([`Viewport::reanchor`]), so reading every row of the
/// view locates the text once per change, not once per row. A version is only
/// compared with the grid it was read from: the viewport follows the active screen's grid and returns to the live
/// screen on every screen switch, which drops the anchor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Anchor {
    at: LineOffset,
    /// The offset found when `at` was in a held row, and the history's version then.
    located: Option<Located>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Located {
    version: u64,
    offset: usize,
}

impl Anchor {
    /// Anchors to `at`, locating it now.
    fn new(grid: &Grid, at: LineOffset) -> Self {
        let (offset, held) = locate(grid, at);
        Self {
            at,
            located: held.then(|| Located {
                version: grid.history().version(),
                offset,
            }),
        }
    }

    /// The kept offset, if the history has not changed since it was found.
    fn current(&self, grid: &Grid) -> Option<usize> {
        self.located
            .filter(|located| located.version == grid.history().version())
            .map(|located| located.offset)
    }

    fn offset(&self, grid: &Grid) -> usize {
        self.current(grid)
            .unwrap_or_else(|| locate(grid, self.at).0)
    }
}

impl Viewport {
    /// Scrolls `delta` rows into history (negative: toward live), clamped to the history held.
    pub(crate) fn scroll(&mut self, grid: &Grid, delta: i64) {
        let held = grid.history().len();
        let max = i64::try_from(held).unwrap_or(i64::MAX);
        let current = i64::try_from(self.offset(grid)).unwrap_or(i64::MAX);
        let target = current.saturating_add(delta).clamp(0, max);
        self.top = history_start(grid, usize::try_from(target).unwrap_or(usize::MAX))
            .map(|at| Anchor::new(grid, at));
    }

    /// Returns to the live screen.
    pub(crate) fn scroll_to_bottom(&mut self) {
        self.top = None;
    }

    /// Locates the top text again if the history changed since it was last located, so that reading the view costs
    /// no lookup: one lookup per call while scrolled back and the history changed, none otherwise. `Terminal`
    /// calls it at the end of every `&mut` path that can change the history (`feed`, `resize`, `take_damage`).
    pub(crate) fn reanchor(&mut self, grid: &Grid) {
        if let Some(top) = self.top.as_mut().filter(|top| top.current(grid).is_none()) {
            *top = Anchor::new(grid, top.at);
        }
    }

    /// How many rows into history the view is. A view whose top text was evicted pins to the oldest row. Costs no
    /// lookup once [`reanchor`](Self::reanchor) has run since the history last changed.
    pub(crate) fn offset(&self, grid: &Grid) -> usize {
        self.top.map_or(0, |top| top.offset(grid))
    }

    /// The row shown at screen row `row`. Costs no lookup once [`reanchor`](Self::reanchor) has run since the
    /// history last changed.
    pub(crate) fn row<'g>(&self, grid: &'g Grid, row: u16) -> Option<&'g Row> {
        if row >= grid.size().rows() {
            return None;
        }
        let offset = self.offset(grid);
        let row = usize::from(row);
        match row.checked_sub(offset) {
            Some(live) => grid.rows().get(live),
            None => grid.history().get(grid.history().len() - offset + row),
        }
    }

    /// Appends the screen rows that changed to `out`; returns whether every row did. Locates the top text again if
    /// the history changed ([`reanchor`](Self::reanchor)).
    pub(crate) fn take_damage(&mut self, grid: &mut Grid, out: &mut Vec<u16>) -> bool {
        self.reanchor(grid);
        let offset = self.offset(grid);
        let top = history_start(grid, offset);
        let base = out.len();
        let full = grid.take_damage(out);
        if top != self.shown {
            self.shown = top;
            out.truncate(base);
            out.extend(0..grid.size().rows());
            return true;
        }
        if offset == 0 || full {
            return full;
        }
        let rows = usize::from(grid.size().rows());
        let mut tail = out.split_off(base);
        tail.retain_mut(|row| {
            let shifted = usize::from(*row) + offset;
            match u16::try_from(shifted) {
                Ok(shifted) if usize::from(shifted) < rows => {
                    *row = shifted;
                    true
                }
                _ => false,
            }
        });
        out.extend(tail);
        false
    }
}

/// How many rows into history the text at `at` is, and whether it is in a held row. Text that was evicted pins to
/// the oldest row.
fn locate(grid: &Grid, at: LineOffset) -> (usize, bool) {
    match grid.locate(at) {
        Some(Point { row, .. }) if row < 0 => (
            usize::try_from(row.unsigned_abs()).unwrap_or(usize::MAX),
            true,
        ),
        Some(_) => (0, false),
        None => (grid.history().len(), false),
    }
}

/// Where the history row `n` rows above the live screen starts; `None` for 0 or a row that is not held.
fn history_start(grid: &Grid, n: usize) -> Option<LineOffset> {
    let row = -i64::try_from(n).unwrap_or(i64::MAX);
    (n > 0)
        .then(|| grid.position_at(Point { row, col: 0 }))
        .flatten()
}

#[cfg(test)]
impl Viewport {
    /// Panics unless the anchor is what locating its text now gives: located against the history as it is, with the
    /// offset a fresh lookup finds. Every `&mut` path of `Terminal` leaves it so.
    pub(crate) fn check_anchor(&self, grid: &Grid) {
        if let Some(top) = self.top {
            assert_eq!(
                top,
                Anchor::new(grid, top.at),
                "the viewport's anchor was not located again after the history changed"
            );
        }
    }

    /// Whether reading a row costs no lookup: the view is live, or its kept offset is current.
    pub(crate) fn costs_no_lookup(&self, grid: &Grid) -> bool {
        self.top.is_none_or(|top| top.current(grid).is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Size;
    use crate::grid::testing::{check_invariants, grid};
    use crate::grid::{Cell, ColumnResize, GridCursor, Styles};

    fn shown(viewport: &Viewport, grid: &Grid) -> Vec<String> {
        (0..grid.size().rows())
            .filter_map(|row| viewport.row(grid, row).map(Row::text))
            .collect()
    }

    /// Scrolls the whole screen up one row, as output at the bottom does: live row 0 enters history.
    fn output(grid: &mut Grid) {
        let last = grid.size().rows() - 1;
        grid.scroll_up(0..=last, 1, Cell::BLANK);
    }

    #[test]
    fn a_snapshot_after_a_damage_report_locates_the_top_text_once() {
        let mut grid = grid(5, 2, 10, &["abcde+", "fghij+", "klmno+", "pq", "r", "s"]);
        let mut viewport = Viewport::default();
        viewport.scroll(&grid, 3);
        assert!(viewport.costs_no_lookup(&grid), "a scroll locates the text");
        assert_eq!(shown(&viewport, &grid), ["fghij", "klmno"]);
        output(&mut grid);
        assert!(
            !viewport.costs_no_lookup(&grid),
            "output changed the history"
        );
        assert_eq!(shown(&viewport, &grid), ["fghij", "klmno"]);
        viewport.take_damage(&mut grid, &mut Vec::new());
        assert!(
            viewport.costs_no_lookup(&grid),
            "a damage report locates it again"
        );
        assert_eq!(viewport.offset(&grid), 4);
        assert_eq!(shown(&viewport, &grid), ["fghij", "klmno"]);
        viewport.check_anchor(&grid);
        check_invariants(&grid);
    }

    #[test]
    fn a_view_whose_top_text_was_evicted_pins_to_the_oldest_row() {
        let mut grid = grid(5, 2, 3, &["a", "b", "c", "d", "e"]);
        let mut viewport = Viewport::default();
        viewport.scroll(&grid, 3);
        assert_eq!(shown(&viewport, &grid), ["a", "b"]);
        output(&mut grid);
        assert_eq!(shown(&viewport, &grid), ["b", "c"]);
        viewport.take_damage(&mut grid, &mut Vec::new());
        assert_eq!(viewport.offset(&grid), 3);
        assert_eq!(shown(&viewport, &grid), ["b", "c"]);
        viewport.check_anchor(&grid);
    }

    #[test]
    fn a_view_after_a_reflow_shows_its_top_text() {
        let mut grid = grid(4, 2, 10, &["abcd+", "efgh+", "ij", "k", "l"]);
        let mut viewport = Viewport::default();
        viewport.scroll(&grid, 2);
        assert_eq!(shown(&viewport, &grid), ["efgh", "ij"]);
        let cursor = GridCursor {
            row: 1,
            col: 0,
            pending_wrap: false,
        };
        let _ = grid.resize_cols(
            Size::new(8, 2),
            ColumnResize::Reflow,
            cursor,
            None,
            &mut Styles::new(),
        );
        assert!(
            !viewport.costs_no_lookup(&grid),
            "the reflow rebuilt the history"
        );
        assert_eq!(shown(&viewport, &grid), ["abcdefgh", "ij"]);
        viewport.take_damage(&mut grid, &mut Vec::new());
        assert!(viewport.costs_no_lookup(&grid));
        assert_eq!(shown(&viewport, &grid), ["abcdefgh", "ij"]);
    }
}
