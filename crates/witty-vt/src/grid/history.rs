//! `History`: the rows that scrolled off the top of a screen, oldest first, and the numbering of their lines.

mod lines;

use std::collections::VecDeque;

use super::position::LineOffset;
use super::{Cell, Grid, Row};
#[cfg(test)]
use super::{StyleId, row::ObservedRow};
use lines::LineIndex;

/// Where a text offset is, relative to the held rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::grid) enum HistoryHit {
    /// The row at this index (0 is the oldest) holds the offset.
    Row(usize),
    /// The text was evicted or cleared.
    Gone,
    /// The text is at or after live row 0.
    Later,
}

/// Scrollback: a bounded queue of rows, the oldest evicted first. A push into a history at or over its cap evicts one
/// row; only a reflow leaves it over the cap ([`History::REFLOW_CAP_MULTIPLE`]).
///
/// History also numbers the logical lines of its grid: every held row has a start (a line number and the offset in
/// that line), its offset kept on the row so that finding it does not walk the line, and the start of live row 0 is kept so
/// numbers continue upward after rows are evicted or cleared. The numbers of held rows never change; a live row's
/// number is derived from the start of live row 0 and the wrap flags above it, so it can change when a flag does
/// (#314 tracks a line id on live rows).
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub struct History {
    rows: VecDeque<Row>,
    cap: usize,
    lines: LineIndex,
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
            lines: LineIndex::default(),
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
    /// line index counts them.
    pub(in crate::grid) fn get_mut(&mut self, i: usize) -> Option<&mut Row> {
        self.rows.get_mut(i)
    }

    /// The rows from the oldest to the newest.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Row> {
        self.rows.iter()
    }

    /// Adds `row` as the newest, numbered as live row 0 was. Returns a row whose buffer the caller can reuse: the
    /// evicted oldest row, or `row` itself when the history keeps nothing.
    pub(crate) fn push(&mut self, mut row: Row) -> Option<Row> {
        let start = self.lines.live();
        let live = start.after(&row);
        if self.cap == 0 {
            self.lines.skip(live);
            return Some(row);
        }
        let evicted = self.evict_if_full();
        self.make_room();
        self.lines.push(self.rows.len(), live);
        row.set_history_start(start.offset);
        self.rows.push_back(row);
        evicted
    }

    /// Evicts the oldest row when the history is at or over its cap, so that a push into a history a reflow left
    /// over the cap keeps it at its count.
    fn evict_if_full(&mut self) -> Option<Row> {
        if self.rows.len() < self.cap {
            return None;
        }
        let held = self.rows.len();
        let oldest = self.rows.pop_front()?;
        self.lines.evict_oldest(held);
        Some(oldest)
    }

    /// Grows the ring by doubling, never past the cap.
    fn make_room(&mut self) {
        let len = self.rows.len();
        if len == self.rows.capacity() && len < self.cap {
            self.rows.reserve_exact(len.max(16).min(self.cap - len));
        }
    }

    /// Removes and returns the newest row; live row 0 starts where it did.
    pub(crate) fn pop_newest(&mut self) -> Option<Row> {
        let index = self.rows.len().checked_sub(1)?;
        let start = self.row_start(index)?;
        let row = self.rows.pop_back()?;
        self.lines.pop_newest(index + 1, start);
        Some(row)
    }

    /// Makes live row 0 start a new line, for a row move that replaced it: the newest held row, if it wraps, ends
    /// its line ([`Row::end_line`]), and the live start moves to the next line number. Held rows keep their starts,
    /// and no number is reused.
    pub(in crate::grid) fn end_line_before_live(&mut self) {
        if let Some(newest) = self.rows.back_mut().filter(|row| row.wraps()) {
            newest.end_line();
        }
        let live = self.lines.live();
        if live.offset > 0 {
            self.lines.skip(LineOffset {
                line: live.line.saturating_add(1),
                offset: 0,
            });
        }
    }

    /// Drops every row and gives back the room of the ring and the line index. Line numbers are not reused.
    pub(crate) fn clear(&mut self) {
        let Self {
            rows,
            cap: _,
            lines,
        } = self;
        lines.clear(rows.len());
        lines.release();
        *rows = VecDeque::new();
    }

    /// Moves live row 0's start to `at`, which must not precede any number already used. The history must hold no
    /// rows: held lines are numbered consecutively up to the live start ([`LineIndex`]), and a jump would break that.
    pub(in crate::grid) fn start_live_at(&mut self, at: LineOffset) {
        debug_assert!(
            self.rows.is_empty(),
            "moving the live start needs an empty history: held lines are numbered consecutively"
        );
        self.lines.skip(at);
    }

    /// Where live row 0 starts.
    pub(in crate::grid) fn live_start(&self) -> LineOffset {
        self.lines.live()
    }

    /// Where the row `index` places after the oldest starts. The row keeps its offset ([`Row::history_start`]); its
    /// line is found in O(log lines held), whatever the length of the line.
    pub(in crate::grid) fn row_start(&self, index: usize) -> Option<LineOffset> {
        let row = self.rows.get(index)?;
        let span = self.lines.span_of_row(index, self.rows.len())?;
        Some(LineOffset {
            line: span.line,
            offset: row.history_start(),
        })
    }

    /// The held row holding `at`: the last row of its line that starts at or before it, by a binary search of the
    /// line's rows (their starts never decrease along a line).
    pub(in crate::grid) fn find(&self, at: LineOffset) -> HistoryHit {
        if at >= self.lines.live() {
            return HistoryHit::Later;
        }
        let Some(span) = self.lines.span_of_line(at.line, self.rows.len()) else {
            return HistoryHit::Gone;
        };
        let starts_at_or_before = |index: usize| {
            self.rows
                .get(index)
                .is_some_and(|row| row.history_start() <= at.offset)
        };
        if !starts_at_or_before(span.first) {
            return HistoryHit::Gone;
        }
        // The line's first row starts at or before `at`: find the first row after it that starts past `at`.
        let (mut low, mut high) = (span.first + 1, span.end);
        while low < high {
            let middle = low + (high - low) / 2;
            if starts_at_or_before(middle) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        HistoryHit::Row(low - 1)
    }

    /// A number that changes whenever the held rows, their starts or the live start change: while it is unchanged,
    /// [`find`](Self::find) and [`row_start`](Self::row_start) give the same answers.
    pub(crate) fn version(&self) -> u64 {
        self.lines.version()
    }

    /// Removes every held row and returns them oldest first, with where the first starts (or where the live screen
    /// starts when none was held). Line numbers are kept, as in [`clear`](Self::clear). Used by a reflow, which
    /// puts the rewrapped rows back with [`rebuild`](Self::rebuild).
    pub(in crate::grid) fn take_rows(&mut self) -> (LineOffset, Vec<Row>) {
        let first = self.row_start(0).unwrap_or_else(|| self.lines.live());
        self.lines.clear(self.rows.len());
        (first, self.rows.drain(..).collect())
    }

    /// Replaces the held rows with `rows`, which start at `starts`, keeping the newest
    /// [`REFLOW_CAP_MULTIPLE`](Self::REFLOW_CAP_MULTIPLE) caps; live row 0 starts at `live`. Used after a reflow. The
    /// rows over the cap stay until pushes evict them, one for each row pushed. The ring and the line index give back
    /// the room a reflow over the cap took once fewer rows need it: they keep room for the larger of the cap and the
    /// rows held. Over the cap, both have room for exactly the rows held (a line each, at most), so neither grows.
    pub(in crate::grid) fn rebuild(
        &mut self,
        rows: Vec<Row>,
        starts: &[LineOffset],
        live: LineOffset,
    ) {
        debug_assert_eq!(rows.len(), starts.len(), "every row needs a start");
        let kept = self.cap.saturating_mul(Self::REFLOW_CAP_MULTIPLE);
        let dropped = rows.len().saturating_sub(kept);
        self.rows.clear();
        let starts = starts.get(dropped..).unwrap_or_default();
        self.rows.reserve_exact(rows.len() - dropped);
        self.rows.extend(
            rows.into_iter()
                .skip(dropped)
                .zip(starts)
                .map(|(mut row, start)| {
                    row.set_history_start(start.offset);
                    row
                }),
        );
        let room = self.cap.max(self.rows.len());
        self.rows.shrink_to(room);
        self.lines.rebuild(starts, live);
        self.lines.shrink_to(room);
        if self.rows.len() > self.cap {
            // Over the cap a push evicts a row for each it adds, so the rows held stay put, but the lines held can
            // grow up to them: room for one line a row now means the index never grows by doubling meanwhile.
            self.lines.reserve_exact(self.rows.len());
        }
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
        self.history.clear();
    }

    /// Blanks every row and drops the scrollback (RIS), keeping the size, the history's cap and the row buffers.
    /// The live rows are numbered after every line the grid held, so a position taken before names nothing after.
    /// Every row is damaged.
    pub(crate) fn reset(&mut self) {
        let next = self
            .live_starts()
            .last()
            .map_or(self.history.live_start().line, |start| start.line)
            .saturating_add(1);
        let Self {
            rows,
            size,
            history,
            damage,
        } = self;
        history.clear();
        history.start_live_at(LineOffset {
            line: next,
            offset: 0,
        });
        let cols = usize::from(size.cols());
        for row in rows {
            row.reset(cols, Cell::BLANK);
        }
        damage.mark_all();
    }
}

#[cfg(test)]
impl History {
    /// The bytes a held row costs beyond its cells: its slot in the ring, and one line-index entry when it is a line
    /// alone. Not counted: the allocator's overhead on the row's own cell buffer (with glibc, up to 16 bytes a row, 24
    /// for rows of 3 columns or fewer), which no test can measure while `unsafe_code` is forbidden.
    pub(in crate::grid) const HEADER_BYTES_PER_ROW: usize =
        size_of::<Row>() + LineIndex::BYTES_PER_LINE;

    /// The slots the ring has room for.
    pub(in crate::grid) fn slots(&self) -> usize {
        self.rows.capacity()
    }

    /// The bytes the ring and the line index hold, beyond the rows' cells.
    pub(in crate::grid) fn header_bytes(&self) -> usize {
        self.rows.capacity() * size_of::<Row>() + self.lines.slots() * LineIndex::BYTES_PER_LINE
    }

    /// Where the row `index` places after the oldest starts, summed over the rows before it in its line, as
    /// [`row_start`](Self::row_start) found it before starts were kept: the oracle the kept starts are checked against
    /// ([`check_invariants`](super::testing::check_invariants)). Only the oldest line can have lost its first rows, so
    /// only its first held row's kept start is trusted; every other line starts at 0.
    pub(in crate::grid) fn summed_row_start(&self, index: usize) -> Option<LineOffset> {
        let span = self.lines.span_of_row(index, self.rows.len())?;
        let base = if span.first == 0 {
            self.rows.front()?.history_start()
        } else {
            0
        };
        let before = self.rows.range(span.first..index).map(Row::content_len);
        let offset = before.fold(base, u32::saturating_add);
        Some(LineOffset {
            line: span.line,
            offset,
        })
    }

    /// Overwrites the kept start of the held row `index`, to show that the checks catch a wrong one.
    pub(in crate::grid) fn set_start_for_test(&mut self, index: usize, offset: u32) {
        if let Some(row) = self.rows.get_mut(index) {
            row.set_history_start(offset);
        }
    }

    /// Moves the live start, to test offsets near `u32::MAX`.
    pub(in crate::grid) fn set_live_for_test(&mut self, at: LineOffset) {
        self.lines.skip(at);
    }

    /// The held rows, oldest first, as a state round trip compares them.
    pub(crate) fn observe<S>(&self, resolve: &impl Fn(StyleId) -> S) -> Vec<ObservedRow<S>> {
        // `cap` is the config's scrollback, which the round trip compares once. `lines` numbers positions, which
        // do not outlive the host that held them, so it is not carried
        // (`docs/engineering/witty-vt/state-writer.md`).
        let Self {
            rows,
            cap: _,
            lines: _,
        } = self;
        rows.iter().map(|row| row.observe(resolve)).collect()
    }
}

#[cfg(test)]
mod tests;
