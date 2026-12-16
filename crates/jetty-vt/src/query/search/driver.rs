//! Walking logical lines in one direction to find the next match, a budget of rows at a time.

use std::ops::{ControlFlow, RangeInclusive};

use super::matcher::{CellMatch, Matcher};
use super::{Search, SearchFrom, SearchStep};
use crate::grid::Point;
use crate::query::lines::{Lines, head};
use crate::query::{Direction, QueryError, TextRange, active_point_past, to_position};
use crate::state::Screens;

/// Looks for `search` from `from`, a whole logical line at a time, until `budget` rows (0 behaves as 1) were
/// visited; a line longer than what is left of the budget goes past it.
///
/// The match must start after `from` going forward and before it going backward; an `At` past its row's last cell
/// is after that cell, and an `Edge` is outside the text, so neither excludes a cell. The logical line holding
/// `from` is searched, unless `from` is where it ends in the direction searched and is excluded; then whole logical
/// lines until `budget` rows of them were searched. The line holding `from` counts toward the budget when it is
/// searched whole.
pub(crate) fn search(
    screens: &Screens,
    search: &Search,
    from: SearchFrom,
    direction: Direction,
    budget: usize,
) -> Result<SearchStep, QueryError> {
    let lines = Lines::new(&screens.active().grid);
    let (from, side) = match from {
        SearchFrom::At(position) => {
            let (point, past) = active_point_past(screens, position)?;
            (point, if past { Side::After } else { Side::At })
        }
        SearchFrom::Edge(screen) if screen != screens.kind() => {
            return Err(QueryError::OtherScreen);
        }
        SearchFrom::Edge(_) => match direction {
            Direction::Forward => (
                Point {
                    row: lines.top(),
                    col: 0,
                },
                Side::Before,
            ),
            Direction::Backward => (
                Point {
                    row: lines.bottom(),
                    col: lines.cols().saturating_sub(1),
                },
                Side::After,
            ),
        },
    };
    let col = lines.row(from.row).map_or(from.col, |row| {
        u16::try_from(head(row, usize::from(from.col))).unwrap_or(from.col)
    });
    let driver = Driver {
        lines,
        direction,
        from: Point { col, ..from },
        side,
    };
    let mut matcher = Matcher::new(search);
    match driver.run(&mut matcher, budget.max(1)) {
        Step::Found(m) => Ok(SearchStep::Found(TextRange {
            start: to_position(screens, m.start)?,
            end: to_position(screens, m.end)?,
        })),
        Step::NotFound => Ok(SearchStep::NotFound),
        Step::More(point) => Ok(SearchStep::More(to_position(screens, point)?)),
    }
}

/// Where a search starts relative to the character at its `from` cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// Just before the character: a forward search includes it.
    Before,
    /// On the character: no search includes it.
    At,
    /// Just after the character: a backward search includes it.
    After,
}

/// How a search over cells ended, before positions are named.
enum Step {
    Found(CellMatch),
    NotFound,
    More(Point),
}

pub(super) fn rows_in(line: &RangeInclusive<i64>) -> usize {
    usize::try_from(line.end() - line.start() + 1).unwrap_or(usize::MAX)
}

/// Walks logical lines away from `from` until one has a match or the budget is spent.
struct Driver<'a> {
    lines: Lines<'a>,
    direction: Direction,
    /// `from`, moved to the cell holding its character.
    from: Point,
    /// Where the search starts relative to `from`'s character.
    side: Side,
}

impl Driver<'_> {
    fn run(&self, matcher: &mut Matcher<'_>, budget: usize) -> Step {
        let mut line = self.lines.logical(self.from.row);
        let mut searched = 0;
        if !self.nothing_beyond() {
            if let Some(m) = self.find_in(matcher, line.clone()) {
                return Step::Found(m);
            }
            if self.includes_from() {
                searched = rows_in(&line);
            }
        }
        loop {
            if searched >= budget {
                return match self.next_line(&line) {
                    Some(_) => Step::More(self.resume_point(&line)),
                    None => Step::NotFound,
                };
            }
            let Some(next) = self.next_line(&line) else {
                return Step::NotFound;
            };
            if let Some(m) = self.find_in(matcher, next.clone()) {
                return Step::Found(m);
            }
            searched += rows_in(&next);
            line = next;
        }
    }

    /// Whether a match starting at `from`'s character is in the direction searched: before it going forward, after
    /// it going backward. Then the line holding `from` is searched whole.
    fn includes_from(&self) -> bool {
        matches!(
            (self.direction, self.side),
            (Direction::Forward, Side::Before) | (Direction::Backward, Side::After)
        )
    }

    /// Whether `from` is where its line ends in the direction searched, and excluded.
    fn nothing_beyond(&self) -> bool {
        if self.includes_from() {
            return false;
        }
        let line = self.lines.logical(self.from.row);
        match self.direction {
            Direction::Forward => {
                self.from.row == *line.end() && self.from.col == self.lines.cols().saturating_sub(1)
            }
            Direction::Backward => self.from.row == *line.start() && self.from.col == 0,
        }
    }

    /// The logical line after `line` in the direction searched.
    fn next_line(&self, line: &RangeInclusive<i64>) -> Option<RangeInclusive<i64>> {
        match self.direction {
            Direction::Forward => {
                let row = line.end() + 1;
                (row <= self.lines.bottom()).then(|| self.lines.logical(row))
            }
            Direction::Backward => {
                let row = line.start() - 1;
                (row >= self.lines.top()).then(|| self.lines.logical(row))
            }
        }
    }

    /// Where the next call starts after `line` was the last one searched.
    fn resume_point(&self, line: &RangeInclusive<i64>) -> Point {
        match self.direction {
            Direction::Forward => Point {
                row: *line.end(),
                col: self.lines.cols().saturating_sub(1),
            },
            Direction::Backward => Point {
                row: *line.start(),
                col: 0,
            },
        }
    }

    /// The first match of `line` after `from` going forward, the last before it going backward; one starting at
    /// `from` when [`includes_from`](Self::includes_from).
    fn find_in(&self, matcher: &mut Matcher<'_>, line: RangeInclusive<i64>) -> Option<CellMatch> {
        let from = (self.from.row, self.from.col);
        let inclusive = self.includes_from();
        let mut found = None;
        matcher.for_each(self.lines, line, |m| {
            let start = (m.start.row, m.start.col);
            let at_from = inclusive && start == from;
            match self.direction {
                Direction::Forward if start > from || at_from => {
                    found = Some(m);
                    ControlFlow::Break(())
                }
                Direction::Backward if start < from || at_from => {
                    found = Some(m);
                    ControlFlow::Continue(())
                }
                Direction::Backward => ControlFlow::Break(()),
                Direction::Forward => ControlFlow::Continue(()),
            }
        });
        found
    }
}
