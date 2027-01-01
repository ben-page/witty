//! `LineNumbers`: the numbers a grid gives its lines, in the order the text reads.
//!
//! A line keeps its number for as long as its text is held, so a number has to be free wherever a row can open. Lines
//! that open at the bottom of the screen take the next multiple of [`GAP`]. A line that opens above another takes a
//! number between that line's and the multiple before it: under a pinned row, above the top row, in the middle of the
//! screen. So the numbers right before a multiple are only ever given to lines that open above that one.
//!
//! No number is given twice, or a position held for a line that is gone would name another: what was used in a gap,
//! and could be given again there, is noted ([`Used`]).
//!
//! A gap can run out. Then every line from there down takes new multiples: a position held for one of them names
//! nothing, and none names other text.

use std::ops::Range;

use super::position::LineOffset;
use super::{Cell, Grid, Row};

/// The line of a row that has no number yet. No line is ever numbered 0.
pub(super) const UNNUMBERED: u64 = 0;
/// How far apart lines are numbered that open at the bottom of the screen.
pub(super) const GAP: u64 = 1 << 28;
/// How far apart lines are numbered that open between two others: a gap takes a million under a pinned row, and a line
/// can still open between two of them.
const STEP: u64 = 1 << 8;
/// How far into a gap a line opens above the others in it, which leaves room for a thousand more above that one, and
/// for a thousand such runs (a pager going back again after its rows left at the top).
const BLOCK: u64 = 1 << 18;
/// Past this, a grid numbers all its lines again from the start. That is after 2^36 lines.
const RUN_OUT: u64 = u64::MAX - (1 << 50);
/// The gaps whose used numbers are kept. Past it those of the older half are forgotten, which then count as full.
const MAX_USED: usize = 1024;

/// Which side of its gap the next line will likely open on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Opening {
    /// Below the lines opening now: text moved up and more may follow.
    Below,
    /// Above them: text moved down.
    Above,
}

/// The numbers from `after` up to `to` were given to lines that stood right below line `after`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Used {
    after: u64,
    to: u64,
}

#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct LineNumbers {
    /// The next number at the bottom of the screen: past every number given.
    next: u64,
    /// The highest line that left above the oldest row held; a line the oldest row goes on with does not count.
    left: u64,
    /// Sorted by `after`.
    used: Vec<Used>,
    /// The gaps after the lines before this one are not all in `used`.
    forgotten: u64,
}

impl LineNumbers {
    pub(super) fn new() -> Self {
        Self {
            next: GAP,
            left: UNNUMBERED,
            used: Vec::new(),
            forgotten: 0,
        }
    }

    /// The first of `count` numbers for lines below every other, [`GAP`] apart.
    pub(super) fn take(&mut self, count: usize) -> u64 {
        let first = self.next;
        self.next = first.saturating_add(GAP.saturating_mul(count as u64));
        first
    }

    /// Whether the grid must number its lines again from the start before it takes more.
    pub(super) fn are_out(&self) -> bool {
        self.next >= RUN_OUT
    }

    /// Notes that line `line` left above the oldest row held.
    pub(super) fn leave(&mut self, line: u64) {
        self.left = line;
    }

    /// Notes that `row` left above the oldest row held. Its line did too, unless the row after it goes on with it.
    pub(super) fn note_left(&mut self, row: &Row) {
        if !row.wraps() {
            self.leave(row.start().line);
        }
    }

    /// The highest number used between line `above` (none: the top of what is held) and the line below it.
    #[inline]
    pub(super) fn used_after(&self, above: Option<u64>) -> u64 {
        let line = above.unwrap_or(self.left);
        if line < self.forgotten {
            return u64::MAX;
        }
        self.find(line).map_or(line, |at| self.used[at].to)
    }

    /// Where `used` holds the gap after line `line`, or where it would.
    #[inline]
    fn find(&self, line: u64) -> Result<usize, usize> {
        // A scroll asks for the lowest gap on the screen more than for any other.
        match self.used.last() {
            None => Err(0),
            Some(last) if last.after < line => Err(self.used.len()),
            Some(last) if last.after == line => Ok(self.used.len() - 1),
            Some(_) => self.used.binary_search_by_key(&line, |used| used.after),
        }
    }

    /// Notes that every number up to `to` may have been used between line `above` and the line below it.
    #[inline]
    pub(super) fn note_used(&mut self, above: Option<u64>, to: u64) {
        let Some(after) = above else {
            self.left = self.left.max(to);
            return;
        };
        match self.find(after) {
            Ok(at) => self.used[at].to = self.used[at].to.max(to),
            Err(at) => self.keep(at, Used { after, to }),
        }
    }

    fn keep(&mut self, at: usize, used: Used) {
        self.used.insert(at, used);
        if self.used.len() > MAX_USED {
            let dropped = self.used.drain(..MAX_USED / 2).next_back();
            self.forgotten = dropped.map_or(self.forgotten, |used| used.after + 1);
        }
    }

    /// Notes that the lines after line `above` (none: the top of what is held) up to line `gone` left the screen, so
    /// that the numbers they used are not given again above line `below`. Nothing asks for the gaps after them again.
    #[inline]
    fn close_up(&mut self, above: Option<u64>, gone: u64, below: u64) {
        let used = self.used_after(Some(gone));
        let from = above.unwrap_or(self.left);
        // Most scrolls find no gap to drop, or one: the last.
        if self.used.last().is_some_and(|last| last.after > from) {
            self.drop_gaps(from, gone);
        }
        // Lines above `below` take only numbers past the multiple before it.
        if used > Self::gap_floor(below) {
            self.note_used(above, used);
        }
    }

    /// Drops what is noted on the gaps after the lines past `from` up to `gone`.
    fn drop_gaps(&mut self, from: u64, gone: u64) {
        let first = self.used.partition_point(|used| used.after <= from);
        let end = self.used.partition_point(|used| used.after <= gone);
        self.used.drain(first..end);
    }

    /// The multiple before `below`.
    fn gap_floor(below: u64) -> u64 {
        (below - 1) / GAP * GAP
    }

    /// `count` unused numbers for lines above line `below`, all past `used`, as the first and the step between them;
    /// `None` when the gap has not that many left.
    #[inline]
    fn between(used: u64, below: u64, count: usize, opening: Opening) -> Option<(u64, u64)> {
        let count = count as u64;
        let floor = used.max(Self::gap_floor(below));
        let room = below.checked_sub(floor)?;
        // One line opens at a time nearly always, and that needs no division.
        let share = |room: u64, parts: u64| match parts {
            1 => room,
            2 => room / 2,
            _ => room / parts,
        };
        let even = share(room, count + 1);
        if even == 0 {
            return None;
        }
        let last = match opening {
            Opening::Below => return Some((floor + even.min(STEP), even.min(STEP))),
            Opening::Above if room >= 2 * BLOCK => floor + BLOCK,
            Opening::Above if even > STEP => below - STEP,
            Opening::Above => below - even,
        };
        let step = share(last - floor, count).min(STEP);
        Some((last - step * (count - 1), step))
    }
}

impl Grid {
    /// Ends the line of live row `row`; the row below then starts a line of its own.
    pub(crate) fn end_line(&mut self, row: u16) {
        let below = usize::from(row) + 1;
        if self.cut_above(below) {
            self.number_lines(below, Opening::Below);
        }
    }

    /// Makes live row `row` go on with the row below it, which is then part of the same line. The row is damaged.
    pub(crate) fn wrap_onto_next(&mut self, row: u16) {
        self.damage.mark(row);
        let row = usize::from(row);
        if self.rows[row].wraps() {
            return;
        }
        if let Some(below) = self.rows.get(row + 1) {
            let joined = self.numbers.used_after(Some(below.start().line));
            let line = self.rows[self.head_of(row)].start().line;
            self.numbers.note_used(Some(line), joined);
        }
        self.rows[row].set_wraps(true);
    }

    /// Ends the line of the row above live row `row` if it wraps: the newest history row for row 0. Returns whether it
    /// did; row `row`, if there is one, then starts a line that has no number yet.
    pub(super) fn cut_above(&mut self, row: usize) -> bool {
        let wrapped = match row.checked_sub(1) {
            Some(above) => {
                let wrapped = self.rows[above].wraps();
                if wrapped {
                    self.rows[above].end_line();
                }
                wrapped
            }
            None => self.history.end_newest_line(),
        };
        if wrapped && let Some(row) = self.rows.get_mut(row) {
            row.set_start(LineOffset::default());
        }
        wrapped
    }

    /// Prepares live rows `removed`, which are not empty, for leaving the screen without reaching history. The row
    /// after them that goes on with a line which leaves otherwise whole keeps its place in it; one whose line stays
    /// above them starts a new line, which has no number yet. Returns whether that happened.
    #[inline]
    pub(super) fn remove_lines(&mut self, removed: Range<usize>) -> bool {
        let (top, end) = (removed.start, removed.end);
        let above = self.line_above(top);
        if self.rows[end - 1].wraps() {
            return self.remove_wrapped(removed, above);
        }
        // Below the last rows a line takes a number of its own, past every other.
        if let Some(below) = self.rows.get(end) {
            let below = below.start().line;
            let gone = self.rows[self.head_of(end - 1)].start().line;
            if Some(gone) != above {
                self.numbers.close_up(above, gone, below);
            }
        }
        self.cut_above(top);
        false
    }

    /// [`remove_lines`](Self::remove_lines) when the last row removed wraps; `above` is the line above them.
    #[cold]
    fn remove_wrapped(&mut self, removed: Range<usize>, above: Option<u64>) -> bool {
        let (top, end) = (removed.start, removed.end);
        let mut cut = false;
        if end < self.rows.len() {
            let head = self.head_of(end - 1);
            // The last line that leaves.
            let mut gone = Some(self.rows[head].start().line);
            let kept = self.start_of(end);
            cut = Some(kept.line) == above;
            if cut {
                self.rows[end].set_start(LineOffset::default());
            } else {
                self.rows[end].set_start(kept);
                // Only the lines before the kept one are gone, if any were among the rows.
                gone = (head > top).then(|| self.line_above(head)).flatten();
            }
            // A row cut from its line has no number yet, and will take one above the line after it.
            let below = self.numbered_from(end);
            if let (Some(gone), Some(below)) = (gone.filter(|_| gone != above), below) {
                self.numbers.close_up(above, gone, below);
            }
        }
        self.cut_above(top);
        cut
    }

    /// The first line with a number that starts on live row `from` or below it.
    fn numbered_from(&self, from: usize) -> Option<u64> {
        let first = self.rows.get(from)?.start().line;
        if first != UNNUMBERED {
            return Some(first);
        }
        (from + 1..self.rows.len())
            .filter(|&row| !self.rows[row - 1].wraps())
            .map(|row| self.rows[row].start().line)
            .find(|&line| line != UNNUMBERED)
    }

    /// Prepares the top `count` live rows for entering history: each start is set, and so is that of the row after
    /// them. When every row leaves and the last one wraps, returns where the row that opens under it starts.
    pub(super) fn settle_top_rows(&mut self, count: usize) -> Option<LineOffset> {
        let mut start = self.rows[0].start();
        for row in 1..=count {
            let above = &self.rows[row - 1];
            let goes_on = above.wraps().then(|| start.after(above));
            let Some(row) = self.rows.get_mut(row) else {
                return goes_on;
            };
            if let Some(goes_on) = goes_on {
                row.set_start(goes_on);
            }
            start = row.start();
        }
        None
    }

    /// Makes live rows `rows` blank rows, each a line of its own, and numbers them. The row after them, if there is
    /// one, starts a line that has a number. `opening` says where the next line will likely open.
    #[inline]
    pub(super) fn open_rows(&mut self, rows: Range<usize>, blank: Cell, opening: Opening) {
        let cols = usize::from(self.size.cols());
        let count = rows.len();
        let found = match self.rows.get(rows.end) {
            _ if self.numbers.are_out() => None,
            None => Some((self.numbers.take(count), GAP)),
            Some(below) => {
                let below = below.start().line;
                let used = self.numbers.used_after(self.line_above(rows.start));
                LineNumbers::between(used, below, count, opening)
            }
        };
        let (mut line, step) = found.unwrap_or((UNNUMBERED, 0));
        let from = rows.start;
        for row in &mut self.rows[rows] {
            row.reset(cols, blank);
            row.set_start(LineOffset { line, offset: 0 });
            line += step;
        }
        if found.is_none() {
            self.number_lines(from, opening);
        }
    }

    /// Numbers the lines without a number that start from live row `from` on, up to the first that has one. `opening`
    /// says where the next line will likely open.
    pub(super) fn number_lines(&mut self, from: usize, opening: Opening) {
        if self.numbers.are_out() {
            return self.number_again();
        }
        let wrapped = |row: usize| row > 0 && self.rows[row - 1].wraps();
        let mut heads = (from..self.rows.len()).filter(|&row| !wrapped(row));
        let mut count = 0;
        let below = loop {
            match heads.next().map(|row| self.rows[row].start().line) {
                Some(UNNUMBERED) => count += 1,
                numbered => break numbered,
            }
        };
        if count == 0 {
            return;
        }
        let Some(below) = below else {
            let first = self.numbers.take(count);
            return self.give_numbers(from, count, (first, GAP));
        };
        let above = self.line_above(from);
        let used = self.numbers.used_after(above);
        if let Some(found) = LineNumbers::between(used, below, count, opening) {
            return self.give_numbers(from, count, found);
        }
        // The gap is full: every line from here down moves past all the others.
        let first = self.numbers.take(self.rows.len());
        self.give_numbers(from, self.rows.len(), (first, GAP));
    }

    /// Numbers the first `count` lines that start from live row `from` on with `first` and every `step` after it.
    fn give_numbers(&mut self, from: usize, count: usize, (first, step): (u64, u64)) {
        let mut wrapped = from > 0 && self.rows[from - 1].wraps();
        let mut numbers = (0..count as u64).map(|i| first + i * step);
        for row in &mut self.rows[from..] {
            if !wrapped {
                let Some(line) = numbers.next() else {
                    return;
                };
                let offset = 0;
                row.set_start(LineOffset { line, offset });
            }
            wrapped = row.wraps();
        }
    }

    /// Numbers every line again from the start, history included, once the numbers have run out. Every position held
    /// so far then names nothing: numbers this high are not given again before the next time.
    #[cold]
    fn number_again(&mut self) {
        self.numbers = LineNumbers::new();
        let Self {
            rows,
            history,
            numbers,
            ..
        } = self;
        let newest = history.newest().map(|row| row.start().line);
        history.number_again(|| numbers.take(1));
        let mut wrapped = false;
        for (index, row) in rows.iter_mut().enumerate() {
            if !wrapped {
                let LineOffset { line, offset } = row.start();
                let goes_on = index == 0 && Some(line) == newest;
                let line = match history.newest() {
                    Some(newest) if goes_on => newest.start().line,
                    _ => numbers.take(1),
                };
                row.set_start(LineOffset { line, offset });
            }
            wrapped = row.wraps();
        }
    }
}

#[cfg(test)]
mod tests;
