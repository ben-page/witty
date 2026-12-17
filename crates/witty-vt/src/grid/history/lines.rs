//! `LineIndex`: which logical line each held history row belongs to.

use std::collections::VecDeque;

use crate::grid::position::LineOffset;

/// The held rows of one logical line, as indexes into the ring.
#[derive(Clone, Copy, Debug)]
pub(super) struct LineSpan {
    pub(super) line: u64,
    /// The index of the line's first held row.
    pub(super) first: usize,
    /// One past the index of its last held row.
    pub(super) end: usize,
}

/// Line bookkeeping for a ring of rows: the first held row of every held line, the number of the oldest held line,
/// and where the live screen starts. Rows are counted by sequence number so that evicting the oldest moves no index:
/// only `head` and the oldest line's bookkeeping change. Where each row starts in its line is kept on the row itself
/// (`Row::history_start`).
///
/// Held lines are numbered consecutively: the line of `firsts[i]` is `oldest_line + i`, and the live start is on the
/// newest held line or the one after it. [`skip`](Self::skip) keeps that only when it moves the live start at most to
/// the line after the newest held one, or when no row is held; `History::start_live_at` asserts the second.
#[derive(Debug, Default)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct LineIndex {
    /// Per held line, the sequence number of its first held row; oldest line first.
    firsts: VecDeque<u64>,
    /// The number of the oldest held line.
    oldest_line: u64,
    /// The sequence number of the oldest held row.
    head: u64,
    /// Where live row 0 starts.
    live: LineOffset,
    /// Changes on every change to the index.
    version: u64,
}

impl LineIndex {
    /// The bytes one held line costs: its first row's sequence number.
    #[cfg(test)]
    pub(super) const BYTES_PER_LINE: usize = size_of::<u64>();

    /// The lines the index has room for.
    #[cfg(test)]
    pub(super) fn slots(&self) -> usize {
        self.firsts.capacity()
    }

    pub(super) fn live(&self) -> LineOffset {
        self.live
    }

    /// A number that changes on every change to the index.
    pub(super) fn version(&self) -> u64 {
        self.version
    }

    fn changed(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    fn sequence(&self, index: usize) -> u64 {
        self.head.saturating_add(index as u64)
    }

    fn index(&self, sequence: u64) -> usize {
        usize::try_from(sequence - self.head).unwrap_or(usize::MAX)
    }

    fn newest_line(&self) -> Option<u64> {
        let lines = u64::try_from(self.firsts.len()).ok()?.checked_sub(1)?;
        Some(self.oldest_line + lines)
    }

    /// Notes that no row was kept: the live screen now starts at `live`.
    pub(super) fn skip(&mut self, live: LineOffset) {
        self.live = live;
        self.changed();
    }

    /// Numbers a row pushed behind `held` rows at the live start, then moves the live start to `live`.
    pub(super) fn push(&mut self, held: usize, live: LineOffset) {
        let start = self.live;
        if self.newest_line().is_none_or(|newest| start.line > newest) {
            if self.firsts.is_empty() {
                self.oldest_line = start.line;
            }
            self.firsts.push_back(self.sequence(held));
        }
        self.live = live;
        self.changed();
    }

    /// Drops the oldest of `held` rows. The rows that remain keep their starts.
    pub(super) fn evict_oldest(&mut self, held: usize) {
        let next = self.head + 1;
        let same_line = held > 1 && self.firsts.get(1) != Some(&next);
        if same_line {
            self.firsts[0] = next;
        } else {
            self.firsts.pop_front();
            self.oldest_line += 1;
        }
        self.head = next;
        self.changed();
    }

    /// Drops the newest of `held` rows, which started at `start`; the live screen now starts there.
    pub(super) fn pop_newest(&mut self, held: usize, start: LineOffset) {
        let sequence = self.sequence(held - 1);
        if self.firsts.back() == Some(&sequence) {
            self.firsts.pop_back();
        }
        self.live = start;
        self.changed();
    }

    /// Forgets `held` rows; the live start, and so every later number, is kept.
    pub(super) fn clear(&mut self, held: usize) {
        self.head = self.sequence(held);
        self.firsts.clear();
        self.changed();
    }

    /// Gives back the room of an index that holds no line, as `History::clear` gives back the ring's.
    pub(super) fn release(&mut self) {
        debug_assert!(
            self.firsts.is_empty(),
            "only an index that holds no line gives its room back"
        );
        self.firsts = VecDeque::new();
    }

    /// Replaces the index to match rows that start at `starts`, with the live screen at `live`.
    pub(super) fn rebuild(&mut self, starts: &[LineOffset], live: LineOffset) {
        self.head = 0;
        self.firsts.clear();
        if let Some(first) = starts.first() {
            self.oldest_line = first.line;
        }
        let mut previous = None;
        for (index, start) in starts.iter().enumerate() {
            if previous.is_none_or(|line| start.line > line) {
                self.firsts.push_back(index as u64);
            }
            previous = Some(start.line);
        }
        self.live = live;
        self.changed();
    }

    /// Makes room for exactly `lines` held lines in all, if there is less.
    pub(super) fn reserve_exact(&mut self, lines: usize) {
        self.firsts
            .reserve_exact(lines.saturating_sub(self.firsts.len()));
    }

    /// Gives back room past `lines` held lines, or past the lines held if more.
    pub(super) fn shrink_to(&mut self, lines: usize) {
        self.firsts.shrink_to(lines);
    }

    /// The line holding row `index` of `held` rows, by a binary search of the held lines.
    pub(super) fn span_of_row(&self, index: usize, held: usize) -> Option<LineSpan> {
        if index >= held {
            return None;
        }
        let sequence = self.sequence(index);
        let at = self.firsts.partition_point(|&first| first <= sequence);
        self.span(at.checked_sub(1)?, held)
    }

    /// The held rows of the line numbered `line`, if any are held.
    pub(super) fn span_of_line(&self, line: u64, held: usize) -> Option<LineSpan> {
        let at = usize::try_from(line.checked_sub(self.oldest_line)?).ok()?;
        self.span(at, held)
    }

    fn span(&self, at: usize, held: usize) -> Option<LineSpan> {
        let first = self.index(*self.firsts.get(at)?);
        let end = self
            .firsts
            .get(at + 1)
            .map_or(held, |&next| self.index(next));
        Some(LineSpan {
            line: self.oldest_line + at as u64,
            first,
            end,
        })
    }
}
