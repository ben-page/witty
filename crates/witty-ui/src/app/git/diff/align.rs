//! Pair changes without crossing context, file or hunk boundaries. The same bounded
//! subsequence algorithm lines up similar rows and finds separate edits within a pair.

use super::{Kind, Pair, Patch};
use std::ops::Range;

/// A pathological change falls back to positional pairing and one changed middle span.
/// Bound both the largest matrix and total work across the entire patch.
const MATRIX: usize = 8_192;
const BUDGET: usize = 2_000_000;

fn affordable(n: usize, m: usize, budget: &mut usize) -> bool {
    let cells = (n + 1).saturating_mul(m + 1);
    if n == 0 || m == 0 || cells > MATRIX || cells > *budget {
        return false;
    }
    *budget -= cells;
    true
}

fn matches(n: usize, m: usize, score: impl Fn(usize, usize) -> usize) -> Vec<(usize, usize)> {
    let mut grid = vec![0; (n + 1) * (m + 1)];
    let at = |i, j| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            grid[at(i, j)] = (grid[at(i + 1, j + 1)] + score(i, j))
                .max(grid[at(i + 1, j)])
                .max(grid[at(i, j + 1)]);
        }
    }
    let mut found = Vec::with_capacity(n.min(m));
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        let best = grid[at(i, j)];
        let value = score(i, j);
        if value != 0 && best == value + grid[at(i + 1, j + 1)] {
            found.push((i, j));
            i += 1;
            j += 1;
        } else if best == grid[at(i + 1, j)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    found
}

fn similarity(a: &str, b: &str) -> usize {
    // Sample both ends. Comparing every byte of a large line for every candidate
    // would turn an otherwise small matrix into a large amount of repeated work.
    let prefix = a
        .bytes()
        .zip(b.bytes())
        .take(48)
        .take_while(|(x, y)| x == y)
        .count();
    let suffix = a
        .bytes()
        .rev()
        .zip(b.bytes().rev())
        .take(48)
        .take_while(|(x, y)| x == y)
        .count();
    1 + prefix + suffix
}

// Keep a word replacement legible even when the two words happen to share letters.
// Punctuation and digits remain individual units for small changes within an expression.
fn pieces(text: &str, span: &Range<usize>) -> Vec<Range<usize>> {
    let mut pieces: Vec<Range<usize>> = Vec::new();
    let mut word = false;
    for (offset, ch) in text[span.clone()].char_indices() {
        let start = span.start + offset;
        let end = start + ch.len_utf8();
        let letter = ch.is_alphabetic();
        if word
            && letter
            && let Some(last) = pieces.last_mut()
        {
            last.end = end;
        } else {
            pieces.push(start..end);
        }
        word = letter;
    }
    pieces
}

fn highlight(
    text: &str,
    mut a: Range<usize>,
    mut b: Range<usize>,
    budget: &mut usize,
    result: &mut Vec<Range<usize>>,
) {
    let left = &text[a.clone()];
    let right = &text[b.clone()];
    let skip: usize = left
        .chars()
        .zip(right.chars())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum();
    a.start += skip;
    b.start += skip;
    let tail: usize = text[a.clone()]
        .chars()
        .rev()
        .zip(text[b.clone()].chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum();
    a.end -= tail;
    b.end -= tail;

    if affordable(a.len(), b.len(), budget) {
        let x = pieces(text, &a);
        let y = pieces(text, &b);
        let score = |i: usize, j: usize| usize::from(text[x[i].clone()] == text[y[j].clone()]);
        for (i, j) in matches(x.len(), y.len(), score) {
            if a.start < x[i].start {
                result.push(a.start..x[i].start);
            }
            if b.start < y[j].start {
                result.push(b.start..y[j].start);
            }
            a.start = x[i].end;
            b.start = y[j].end;
        }
    }
    if !a.is_empty() {
        result.push(a);
    }
    if !b.is_empty() {
        result.push(b);
    }
}

impl Patch {
    fn pair(&mut self, left: Option<usize>, right: Option<usize>) {
        for i in left.into_iter().chain(right) {
            self.rows[i].split = self.split.len();
        }
        self.before.extend(left);
        self.after.extend(right);
        self.split.push(Pair::Sides(left, right));
    }

    fn replacement(&mut self, left: Option<usize>, right: Option<usize>, budget: &mut usize) {
        if let (Some(a), Some(b)) = (left, right) {
            self.rows[a].target = self.rows[b].right;
            highlight(
                &self.text,
                self.rows[a].body(),
                self.rows[b].body(),
                budget,
                &mut self.changes,
            );
        }
        self.pair(left, right);
        let note = |i: usize| {
            self.rows
                .get(i + 1)
                .and_then(|r| (r.kind == Kind::Note).then_some(i + 1))
        };
        let notes = (left.and_then(note), right.and_then(note));
        if notes != (None, None) {
            self.pair(notes.0, notes.1);
        }
    }

    fn block(&mut self, a: &[usize], b: &[usize], budget: &mut usize) {
        let (n, m) = (a.len(), b.len());
        if n == m || !affordable(n, m, budget) {
            for i in 0..n.max(m) {
                self.replacement(a.get(i).copied(), b.get(i).copied(), budget);
            }
            return;
        }
        let score = |i: usize, j: usize| {
            similarity(
                &self.text[self.rows[a[i]].body()],
                &self.text[self.rows[b[j]].body()],
            )
        };
        let mut found = matches(n, m, score);
        found.push((n, m));
        let (mut old, mut new) = (0, 0);
        for (i, j) in found {
            for &line in &a[old..i] {
                self.replacement(Some(line), None, budget);
            }
            for &line in &b[new..j] {
                self.replacement(None, Some(line), budget);
            }
            if i < n && j < m {
                self.replacement(Some(a[i]), Some(b[j]), budget);
            }
            old = i + 1;
            new = j + 1;
        }
    }

    // Point an unpaired deletion to the following new line if available. At the end
    // of a hunk, keep an editor from jumping beyond the last known replacement.
    fn deletions(&mut self, start: usize, next: usize, last: usize) {
        let mut following = self
            .rows
            .get(next)
            .and_then(|r| r.right)
            .or(self.rows[last].right);
        for &pair in self.split[start..].iter().rev() {
            if let Pair::Sides(old, new) = pair {
                if let Some(n) = new.and_then(|i| self.rows[i].right) {
                    following = Some(n);
                } else if let Some(i) = old
                    && self.rows[i].kind == Kind::Removed
                    && following.is_some()
                {
                    self.rows[i].target = following;
                }
            }
        }
    }

    pub(super) fn align(&mut self) {
        let mut budget = BUDGET;
        let mut i = 0;
        let (mut old, mut new) = (Vec::new(), Vec::new());
        while i < self.rows.len() {
            let row = &mut self.rows[i];
            if !matches!(row.kind, Kind::Removed | Kind::Added) {
                if row.kind == Kind::Text && row.target.is_some() {
                    self.pair(Some(i), Some(i));
                } else {
                    row.split = self.split.len();
                    self.split.push(Pair::Wide(i));
                }
                i += 1;
                continue;
            }
            old.clear();
            new.clear();
            for (kind, lines) in [(Kind::Removed, &mut old), (Kind::Added, &mut new)] {
                while self.rows.get(i).is_some_and(|r| r.kind == kind) {
                    lines.push(i);
                    i += 1;
                    if self.rows.get(i).is_some_and(|r| r.kind == Kind::Note) {
                        i += 1;
                    }
                }
            }
            let start = self.split.len();
            self.block(&old, &new, &mut budget);
            if !old.is_empty()
                && let Some(&last) = new.last()
            {
                self.deletions(start, i, last);
            }
        }
        self.changes.sort_unstable_by_key(|r| r.start);
    }
}
