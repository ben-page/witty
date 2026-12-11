//! Words and lines around a position.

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

/// A span, and whether its walk stopped at the row budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// The span's first and last positions.
    pub range: TextRange,
    /// The word goes on past `range`: the walk stopped at its row budget. Always false for a line.
    pub stopped: bool,
}

/// The span of `kind` around `at`; `word_chars` are the punctuation characters that belong to words.
///
/// A word is the run of characters of one class (blanks, word characters, or one other character) that holds
/// `at`, read across soft wraps, within the `budget` rows centred on the row of `at`'s character (0 behaves as 1;
/// one row more on each side is read to tell whether the word goes on). A line is the whole logical line.
pub(crate) fn span(
    screens: &Screens,
    at: Position,
    kind: SpanKind,
    word_chars: &str,
    budget: usize,
) -> Result<Span, QueryError> {
    let point = active_point(screens, at)?;
    let lines = Lines::new(&screens.active().grid);
    let (start, end, stopped) = match kind {
        SpanKind::Word => word(lines, point, word_chars, budget),
        SpanKind::Line => {
            let (start, end) = line(lines, point);
            (start, end, false)
        }
    };
    Ok(Span {
        range: TextRange {
            start: to_position(screens, start)?,
            end: to_position(screens, end)?,
        },
        stopped,
    })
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
fn word(lines: Lines<'_>, at: Point, word_chars: &str, budget: usize) -> (Point, Point, bool) {
    let whole = Walker::new(lines, word_chars);
    let Some(glyph) = whole.glyph(at).or_else(|| {
        let next = Glyph {
            first: at,
            last: at,
            class: Class::Blank,
        };
        whole.after(&next)
    }) else {
        return (at, at, false);
    };
    let walker = whole.within(glyph.first.row, budget);
    let same = |g: &Glyph| g.class == glyph.class;
    let mut first = glyph;
    while let Some(previous) = walker.before(&first).filter(same) {
        first = previous;
    }
    let mut last = glyph;
    while let Some(next) = walker.after(&last).filter(same) {
        last = next;
    }
    let stopped = whole.before(&first).is_some_and(|g| same(&g))
        || whole.after(&last).is_some_and(|g| same(&g));
    (first.first, last.last, stopped)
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
mod tests {
    use super::*;
    use crate::grid::testing::grid;

    fn pt(row: i64, col: u16) -> Point {
        Point { row, col }
    }

    #[test]
    fn classes() {
        assert_eq!(class(' ', ""), Class::Blank);
        for c in ['a', '9', 'é', '世'] {
            assert_eq!(class(c, ""), Class::Word, "{c}");
        }
        assert_eq!(class('_', ""), Class::Other('_'));
        assert_eq!(class('_', "_-"), Class::Word);
        assert_eq!(class('(', ""), Class::Other('('));
    }

    #[test]
    fn a_word_span_stops_at_its_bound() {
        // One token over eight rows: six in history (-6 to -1), two live.
        let mut text = vec!["abcd+"; 7];
        text.push("ab");
        let g = grid(4, 2, 100, &text);
        let lines = Lines::new(&g);
        let word = |budget| word(lines, pt(-3, 2), "", budget);
        assert_eq!(word(3), (pt(-4, 0), pt(-2, 3), true), "one row each side");
        assert_eq!(
            word(2),
            (pt(-3, 0), pt(-2, 3), true),
            "the extra row goes below"
        );
        assert_eq!(word(0), (pt(-3, 0), pt(-3, 3), true), "0 behaves as 1");
        assert_eq!(word(7), (pt(-6, 0), pt(0, 3), true), "one row short below");
        assert_eq!(
            word(8),
            (pt(-6, 0), pt(1, 1), false),
            "the word ends at its bound"
        );
        assert_eq!(word(usize::MAX), (pt(-6, 0), pt(1, 1), false));
    }

    #[test]
    fn a_bounded_word_span_does_not_stop_at_a_class_change() {
        // The bound ends on a row whose word ends with it: the next row goes on, but with a blank.
        let g = grid(4, 3, 100, &["abcd+", "efgh+", " xyz"]);
        let lines = Lines::new(&g);
        assert_eq!(word(lines, pt(0, 1), "", 2), (pt(0, 0), pt(1, 3), false));
    }

    #[test]
    fn a_word_span_bound_inside_a_wide_character_keeps_it_whole() {
        // `abc` and a leading spacer, then `中de`, `fg中`, `hi`: one token; row -1 is in history.
        let g = grid(4, 3, 100, &["abc>+", "中de+", "fg中+", "hi"]);
        let lines = Lines::new(&g);
        let word = |at, budget| word(lines, at, "", budget);
        // On the spacer half: the walk centres on the wide character's row and starts at its first half.
        assert_eq!(word(pt(0, 1), 1), (pt(0, 0), pt(0, 3), true));
        // A wide character in a row's last two columns ends the span at its second half.
        assert_eq!(word(pt(1, 0), 1), (pt(1, 0), pt(1, 3), true));
        // The leading spacer before the bound is not text: the span ends before it.
        assert_eq!(word(pt(-1, 0), 1), (pt(-1, 0), pt(-1, 2), true));
        assert_eq!(word(pt(0, 1), 100), (pt(-1, 0), pt(2, 1), false));
    }
}
