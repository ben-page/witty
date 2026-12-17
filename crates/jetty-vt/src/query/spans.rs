//! Words and lines around a position.
//!
//! A word starts in the rows centred on the click. Each step checks the cuts against the
//! clicked class and extends the older end first. Eviction clips the start to the oldest
//! cell held or makes the walk stale if the end is gone. A fixed offset limits the walk
//! even when output keeps extending the line, while a line selection always finishes at once.

mod resume;

pub(crate) use resume::walk_word;

use super::lines::Lines;
use super::{QueryError, TextRange, active_point, to_position};
use crate::grid::{CellKind, Point, Position};
use crate::state::Screens;

/// What kind of span to select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpanKind {
    /// The word at the position.
    Word,
    /// The whole logical line at the position.
    Line,
}

/// The result of one step of a word or line selection.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum SpanStep {
    /// Both ends of the selection.
    Done(TextRange),
    /// The word continues. Resume with [`Terminal::walk_word`](crate::Terminal::walk_word).
    More(WordWalk),
}

/// A word selection in progress. Positions survive scrolling and reflow between steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordWalk {
    range: TextRange,
    open: Open,
    bound: Position,
}

/// Which ends still have neighbours of the clicked character's class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Open {
    class: Class,
    older: bool,
    newer: bool,
}

pub(crate) fn span(
    screens: &Screens,
    at: Position,
    kind: SpanKind,
    word_chars: &str,
    budget: usize,
) -> Result<SpanStep, QueryError> {
    let point = active_point(screens, at)?;
    let lines = Lines::new(&screens.active().grid);
    let (start, end, open) = match kind {
        SpanKind::Word => word(lines, point, word_chars, budget),
        SpanKind::Line => {
            let (start, end) = line(lines, point);
            (start, end, None)
        }
    };
    let range = TextRange {
        start: to_position(screens, start)?,
        end: to_position(screens, end)?,
    };
    let Some(open) = open else {
        return Ok(SpanStep::Done(range));
    };
    // Output can keep extending this line. Fix the furthest row we may read by offset
    // so a resize or eviction cannot move the limit.
    let rows = u32::try_from(lines.bottom() - lines.top() + 1).unwrap_or(u32::MAX);
    let cells = rows.saturating_mul(u32::from(lines.cols()));
    let offset = at.offset().saturating_add(cells);
    let bound = Position::new(at.screen(), at.line(), offset);
    Ok(SpanStep::More(WordWalk { range, open, bound }))
}

/// What a character is for word selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Blank,
    Word,
    /// Punctuation: each character is a class of its own.
    Other(char),
}

/// The class of `c`: a word character is alphanumeric or listed in `word_chars`.
#[must_use]
fn class(c: char, word_chars: &str) -> Class {
    if c == ' ' {
        Class::Blank
    } else if c.is_alphanumeric() || word_chars.contains(c) {
        Class::Word
    } else {
        Class::Other(c)
    }
}

/// A character of text: the cells it covers and its class.
#[derive(Clone, Copy)]
struct Glyph {
    first: Point,
    last: Point,
    class: Class,
}

/// Moves between glyphs across soft wraps, never across a hard break, and never past the rows `top` to `bottom`.
#[derive(Clone, Copy)]
struct Walker<'a> {
    lines: Lines<'a>,
    word_chars: &'a str,
    top: i64,
    bottom: i64,
}

impl<'a> Walker<'a> {
    /// A walker over every row of `lines`.
    fn new(lines: Lines<'a>, word_chars: &'a str) -> Self {
        Self {
            lines,
            word_chars,
            top: lines.top(),
            bottom: lines.bottom(),
        }
    }

    /// This walker kept to the `budget` rows centred on `row` (0 behaves as 1).
    fn within(self, row: i64, budget: usize) -> Self {
        let budget = i64::try_from(budget.max(1)).unwrap_or(i64::MAX);
        Self {
            top: self.top.max(row.saturating_sub((budget - 1) / 2)),
            bottom: self.bottom.min(row.saturating_add(budget / 2)),
            ..self
        }
    }

    /// The glyph covering `at`; `None` on a leading spacer, which is not text.
    fn glyph(&self, at: Point) -> Option<Glyph> {
        let row = self.lines.row(at.row)?;
        let cell = row.cells().get(usize::from(at.col))?;
        let (first, last) = match cell.kind() {
            CellKind::Narrow => (at.col, at.col),
            CellKind::Wide => (at.col, at.col + 1),
            CellKind::Spacer => (at.col.saturating_sub(1), at.col),
            CellKind::LeadingSpacer => return None,
        };
        let ch = row.cells().get(usize::from(first))?.ch();
        Some(Glyph {
            first: Point {
                row: at.row,
                col: first,
            },
            last: Point {
                row: at.row,
                col: last,
            },
            class: class(ch, self.word_chars),
        })
    }

    fn first(&self, mut at: Glyph) -> Glyph {
        while let Some(previous) = self.before(&at).filter(|g| g.class == at.class) {
            at = previous;
        }
        at
    }

    fn last(&self, mut at: Glyph) -> Glyph {
        while let Some(next) = self.after(&at).filter(|g| g.class == at.class) {
            at = next;
        }
        at
    }

    /// The glyph before `glyph`, skipping leading spacers.
    fn before(&self, glyph: &Glyph) -> Option<Glyph> {
        let mut at = glyph.first;
        loop {
            at = if at.col > 0 {
                Point {
                    col: at.col - 1,
                    ..at
                }
            } else if at.row > self.top && self.lines.row(at.row - 1)?.wraps() {
                Point {
                    row: at.row - 1,
                    col: self.lines.cols().checked_sub(1)?,
                }
            } else {
                return None;
            };
            if let Some(found) = self.glyph(at) {
                return Some(found);
            }
        }
    }

    /// The glyph after `glyph`, skipping leading spacers.
    fn after(&self, glyph: &Glyph) -> Option<Glyph> {
        let mut at = glyph.last;
        loop {
            at = if at.col + 1 < self.lines.cols() {
                Point {
                    col: at.col + 1,
                    ..at
                }
            } else if at.row < self.bottom && self.lines.row(at.row)?.wraps() {
                Point {
                    row: at.row + 1,
                    col: 0,
                }
            } else {
                return None;
            };
            if let Some(found) = self.glyph(at) {
                return Some(found);
            }
        }
    }
}

/// The first and last cell of the run of glyphs sharing `at`'s class, within the `budget` rows centred on the row
/// of `at`'s glyph, and whether the run goes on past them. An `at` on a leading spacer stands for the glyph that
/// follows it.
fn word(
    lines: Lines<'_>,
    at: Point,
    word_chars: &str,
    budget: usize,
) -> (Point, Point, Option<Open>) {
    let whole = Walker::new(lines, word_chars);
    let Some(glyph) = whole.glyph(at).or_else(|| {
        let next = Glyph {
            first: at,
            last: at,
            class: Class::Blank,
        };
        whole.after(&next)
    }) else {
        return (at, at, None);
    };
    let walker = whole.within(glyph.first.row, budget);
    let same = |g: &Glyph| g.class == glyph.class;
    let first = walker.first(glyph);
    let last = walker.last(glyph);
    let older = whole.before(&first).is_some_and(|g| same(&g));
    let newer = whole.after(&last).is_some_and(|g| same(&g));
    let open = (older || newer).then_some(Open {
        class: glyph.class,
        older,
        newer,
    });
    (first.first, last.last, open)
}

/// The whole logical line holding `at`.
fn line(lines: Lines<'_>, at: Point) -> (Point, Point) {
    let rows = lines.logical(at.row);
    (
        Point {
            row: *rows.start(),
            col: 0,
        },
        Point {
            row: *rows.end(),
            col: lines.cols().saturating_sub(1),
        },
    )
}

#[cfg(test)]
mod tests;
