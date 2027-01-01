//! `History`: the rows that scrolled off the top of a screen, oldest first.

use std::collections::VecDeque;

use super::numbers::{Opening, UNNUMBERED};
use super::position::LineOffset;
use super::{Cell, Grid, Row};
#[cfg(test)]
use super::{StyleId, row::ObservedRow};

/// Scrollback: a bounded queue of rows, the oldest evicted first. A push into a history at or over its cap evicts one
/// row; only a reflow leaves it over the cap ([`History::REFLOW_CAP_MULTIPLE`]).
///
/// Every held row knows its line and where it starts in it (`Row::start`), which never change while it is held.
/// Starts rise from row to row, so a binary search finds the row holding a position.
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub struct History {
    rows: VecDeque<Row>,
    cap: usize,
    /// Changes whenever the held rows or their starts do.
    version: u64,
}

impl History {
    /// A reflow keeps the rows it produced up to this many times the cap; pushes then evict one row for each they add,
    /// so the excess neither grows nor is trimmed. The multiple holds while four caps of the largest `scrollback_lines`
    /// fit in 256 MiB of row headers (`a_held_row_costs_the_bytes_the_multiple_assumes`).
    pub const REFLOW_CAP_MULTIPLE: usize = 4;

    pub(crate) fn new(cap: usize) -> Self {
        Self {
            rows: VecDeque::new(),
            cap,
            version: 0,
        }
    }

    /// The number of rows held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether no row is held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The most rows pushes keep. A reflow may leave more, up to
    /// [`REFLOW_CAP_MULTIPLE`](Self::REFLOW_CAP_MULTIPLE) times as many, which pushes then hold at that count.
    #[must_use]
    pub fn cap(&self) -> usize {
        self.cap
    }

    /// The row `i` places after the oldest.
    #[must_use]
    pub fn get(&self, i: usize) -> Option<&Row> {
        self.rows.get(i)
    }

    /// The row `i` places after the oldest, to change what it is to its command. Its text and wrap must stay: the
    /// starts of the rows after it count them.
    pub(in crate::grid) fn get_mut(&mut self, i: usize) -> Option<&mut Row> {
        self.rows.get_mut(i)
    }

    /// The rows from the oldest to the newest.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Row> {
        self.rows.iter()
    }

    /// Adds `row` as the newest; its start must be set, after that of every held row. Returns the row that is held no
    /// longer, whose buffer the caller can reuse: the evicted oldest row, or `row` itself when the history keeps
    /// nothing.
    pub(crate) fn push(&mut self, row: Row) -> Option<Row> {
        self.changed();
        if self.cap == 0 {
            return Some(row);
        }
        let evicted = self.evict_if_full();
        self.make_room();
        self.rows.push_back(row);
        evicted
    }

    fn changed(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    /// Evicts the oldest row when the history is at or over its cap, so that a push into a history a reflow left
    /// over the cap keeps it at its count.
    fn evict_if_full(&mut self) -> Option<Row> {
        (self.rows.len() >= self.cap)
            .then(|| self.rows.pop_front())
            .flatten()
    }

    /// Grows the ring by doubling, never past the cap.
    fn make_room(&mut self) {
        let len = self.rows.len();
        if len == self.rows.capacity() && len < self.cap {
            self.rows.reserve_exact(len.max(16).min(self.cap - len));
        }
    }

    /// The newest row held.
    pub(in crate::grid) fn newest(&self) -> Option<&Row> {
        self.rows.back()
    }

    /// Removes and returns the newest row; its start goes with it.
    pub(crate) fn pop_newest(&mut self) -> Option<Row> {
        let row = self.rows.pop_back()?;
        self.changed();
        Some(row)
    }

    /// Ends the newest row's line if it wraps ([`Row::end_line`]), for a row move that replaced the live row it went on
    /// with; returns whether it did. Starts stay.
    pub(in crate::grid) fn end_newest_line(&mut self) -> bool {
        let Some(newest) = self.rows.back_mut().filter(|row| row.wraps()) else {
            return false;
        };
        newest.end_line();
        self.changed();
        true
    }

    /// Drops every row and gives back the room of the ring.
    pub(crate) fn clear(&mut self) {
        self.rows = VecDeque::new();
        self.changed();
    }

    /// Where the row `index` places after the oldest starts.
    pub(in crate::grid) fn row_start(&self, index: usize) -> Option<LineOffset> {
        self.rows.get(index).map(Row::start)
    }

    /// The highest held line before line `line`.
    pub(in crate::grid) fn line_before(&self, line: u64) -> Option<u64> {
        let from = self.rows.partition_point(|row| row.start().line < line);
        Some(self.row_start(from.checked_sub(1)?)?.line)
    }

    /// The held row holding `at`: the last row of its line that starts at or before it. `None` when none does, as the
    /// text was evicted, cleared or removed from the screen, or is on the live screen still.
    pub(in crate::grid) fn find(&self, at: LineOffset) -> Option<usize> {
        let past = self.rows.partition_point(|row| row.start() <= at);
        let index = past.checked_sub(1)?;
        (self.row_start(index)?.line == at.line).then_some(index)
    }

    /// A number that changes whenever the held rows or their starts change: while it is unchanged,
    /// [`find`](Self::find) and [`row_start`](Self::row_start) give the same answers.
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    /// Removes every held row and returns them oldest first. Used by a reflow, which puts the rewrapped rows back with
    /// [`rebuild`](Self::rebuild).
    pub(in crate::grid) fn take_rows(&mut self) -> Vec<Row> {
        self.changed();
        self.rows.drain(..).collect()
    }

    /// Replaces the held rows with `rows`, their starts set, keeping the newest
    /// [`REFLOW_CAP_MULTIPLE`](Self::REFLOW_CAP_MULTIPLE) caps and giving each older one to `gone`. Used after a
    /// reflow. The rows over the cap stay until pushes evict them, one for each row pushed. The ring gives back the
    /// room a reflow over the cap took once fewer rows need it: it keeps room for the larger of the cap and the rows
    /// held, so over the cap it does not grow.
    pub(in crate::grid) fn rebuild(&mut self, mut rows: Vec<Row>, gone: impl FnMut(Row)) {
        let kept = self.cap.saturating_mul(Self::REFLOW_CAP_MULTIPLE);
        let dropped = rows.len().saturating_sub(kept);
        rows.drain(..dropped).for_each(gone);
        self.rows.clear();
        self.rows.reserve_exact(rows.len());
        self.rows.extend(rows);
        self.rows.shrink_to(self.cap.max(self.rows.len()));
        self.changed();
    }

    /// Gives every held line the next number `next` returns, oldest first; the rows keep their offsets.
    pub(in crate::grid) fn number_again(&mut self, mut next: impl FnMut() -> u64) {
        let mut last = (UNNUMBERED, UNNUMBERED);
        for row in &mut self.rows {
            let LineOffset { line, offset } = row.start();
            if line != last.0 {
                last = (line, next());
            }
            row.set_start(LineOffset {
                line: last.1,
                offset,
            });
        }
        self.changed();
    }
}

impl Grid {
    /// Pushes the screen's text into history, then blanks every row with `blank`. Blank rows after the last
    /// non-blank one are not pushed.
    pub(crate) fn push_screen(&mut self, blank: Cell) {
        let pushed = self
            .rows
            .iter()
            .rposition(|row| !row.is_blank())
            .map_or(0, |last| last + 1);
        if let (Some(last), Ok(n)) = (self.size.rows().checked_sub(1), u16::try_from(pushed)) {
            self.scroll_up(0..=last, n, blank);
        }
        let cols = usize::from(self.size.cols());
        for row in &mut self.rows {
            row.reset(cols, blank);
        }
        self.damage.mark_range(0..self.size.rows());
    }

    /// Drops the scrollback; line numbers are not reused.
    pub(crate) fn clear_history(&mut self) {
        if let Some(newest) = self.history.newest() {
            // Live row 0 can go on with the newest line, whose number is then not gone.
            let line = newest.start().line;
            let gone = if newest.wraps() {
                self.history.line_before(line)
            } else {
                Some(line)
            };
            if let Some(line) = gone {
                self.numbers.leave(line);
            }
        }
        self.history.clear();
    }

    /// Blanks every row and drops the scrollback (RIS), keeping the size, the history's cap and the row buffers.
    /// The live rows are numbered after every line the grid held, so a position taken before names nothing after.
    /// Every row is damaged.
    pub(crate) fn reset(&mut self) {
        self.history.clear();
        let cols = usize::from(self.size.cols());
        for row in &mut self.rows {
            row.reset(cols, Cell::BLANK);
            row.set_start(LineOffset::default());
        }
        self.number_lines(0, Opening::Below);
        self.damage.mark_all();
    }
}

#[cfg(test)]
impl History {
    /// The bytes a held row costs beyond its cells: its slot in the ring. Not counted: the allocator's overhead on the
    /// row's own cell buffer (with glibc, up to 16 bytes a row, 24 for rows of 3 columns or fewer), which no test can
    /// measure while `unsafe_code` is forbidden.
    pub(in crate::grid) const HEADER_BYTES_PER_ROW: usize = size_of::<Row>();

    /// The slots the ring has room for.
    pub(in crate::grid) fn slots(&self) -> usize {
        self.rows.capacity()
    }

    /// Where the row `index` places after the oldest starts, summed over the rows before it in its line: the oracle
    /// the kept starts are checked against ([`check_invariants`](super::testing::check_invariants)). A line's first
    /// held row is trusted; it does not start at 0 when rows before it were evicted or removed from the screen.
    pub(in crate::grid) fn summed_row_start(&self, index: usize) -> Option<LineOffset> {
        let line = self.row_start(index)?.line;
        let first = self.rows.partition_point(|row| row.start().line < line);
        let before = self.rows.range(first..index);
        Some(before.fold(self.row_start(first)?, LineOffset::after))
    }

    /// Overwrites the kept start of the held row `index`, to show that the checks catch a wrong one.
    pub(in crate::grid) fn set_start_for_test(&mut self, index: usize, offset: u32) {
        if let Some(row) = self.rows.get_mut(index) {
            let line = row.start().line;
            row.set_start(LineOffset { line, offset });
        }
    }

    /// The held rows, oldest first, as a state round trip compares them.
    pub(crate) fn observe<S>(&self, resolve: &impl Fn(StyleId) -> S) -> Vec<ObservedRow<S>> {
        // `cap` is the config's scrollback, which the round trip compares once. `version` says when to look up a
        // position again, and positions do not outlive the host that held them
        // (`docs/engineering/witty-vt/state-writer.md`).
        let Self {
            rows,
            cap: _,
            version: _,
        } = self;
        rows.iter().map(|row| row.observe(resolve)).collect()
    }
}

#[cfg(test)]
mod tests;
