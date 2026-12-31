//! A shell query seeks a prompt, then scans forward for its output if requested.
//! Save positions only at step boundaries and marks, never on every visited row.

use super::{
    Direction, Lines, MarkKinds, Point, Position, QueryError, Screens, TextRange, active_point,
    has_mark, to_position,
};
use crate::grid::Row;

/// Which shell boundary or range to look up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MarkQuery {
    /// Nearest prompt strictly above the starting row.
    PreviousPrompt,
    /// Nearest prompt strictly below the starting row.
    NextPrompt,
    /// First row of the nearest failed command that starts strictly above the starting row.
    PreviousFailed,
    /// Prompt at or above the starting row.
    CommandPrompt,
    /// Output of the command at the starting row.
    CommandOutput,
    /// Output at the live cursor, stepping back once when the cursor is on a prompt.
    LastCommandOutput,
}

/// A shell query's answer or its continuation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum MarkStep {
    /// A prompt (a one-cell range), output, or no matching marks.
    Done(Option<TextRange>),
    /// Resume with [`Terminal::walk_marks`](crate::Terminal::walk_marks).
    More(MarkWalk),
}

/// A shell query suspended between rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkWalk {
    next: Position,
    phase: Phase,
    cursor: Position,
    bottom: Position,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Prompt(Direction),
    Failed,
    Command,
    Output {
        prompt: Position,
        start: Option<Position>,
    },
}

fn start_of(screens: &Screens, row: i64) -> Result<Position, QueryError> {
    to_position(screens, Point { row, col: 0 })
}

pub(crate) fn mark_span(
    screens: &Screens,
    at: Position,
    query: MarkQuery,
    budget: usize,
) -> Result<MarkStep, QueryError> {
    let at = active_point(screens, at)?.row;
    let screen = screens.active();
    let lines = Lines::new(&screen.grid);
    let cursor = i64::from(screen.cursor.row());
    let (row, phase) = match query {
        MarkQuery::PreviousPrompt => (at - 1, Phase::Prompt(Direction::Backward)),
        MarkQuery::PreviousFailed => (at - 1, Phase::Failed),
        MarkQuery::NextPrompt => (at + 1, Phase::Prompt(Direction::Forward)),
        MarkQuery::CommandPrompt => (at, Phase::Prompt(Direction::Backward)),
        MarkQuery::CommandOutput => (at, Phase::Command),
        MarkQuery::LastCommandOutput => {
            if has_mark(lines, cursor, MarkKinds::PROMPT) {
                if has_mark(lines, cursor, MarkKinds::OUTPUT) {
                    return Ok(MarkStep::Done(None));
                }
                (cursor - 1, Phase::Command)
            } else {
                (cursor, Phase::Command)
            }
        }
    };
    if lines.row(row).is_none() {
        return Ok(MarkStep::Done(None));
    }
    let walk = MarkWalk {
        next: start_of(screens, row)?,
        phase,
        cursor: start_of(screens, cursor)?,
        bottom: start_of(screens, lines.bottom())?,
    };
    walk_marks(screens, walk, budget)
}

pub(crate) fn walk_marks(
    screens: &Screens,
    mut walk: MarkWalk,
    budget: usize,
) -> Result<MarkStep, QueryError> {
    let lines = Lines::new(&screens.active().grid);
    let mut row = active_point(screens, walk.next)?.row;
    // Appending output cannot keep extending a running query.
    let bottom = active_point(screens, walk.bottom)?.row;
    if let Phase::Output { prompt, .. } = walk.phase
        && !has_mark(lines, active_point(screens, prompt)?.row, MarkKinds::PROMPT)
    {
        return Ok(MarkStep::Done(None));
    }
    for _ in 0..budget.max(1) {
        let is_prompt = has_mark(lines, row, MarkKinds::PROMPT);
        match &mut walk.phase {
            Phase::Prompt(direction) => {
                if is_prompt {
                    let at = start_of(screens, row)?;
                    return Ok(MarkStep::Done(Some(TextRange { start: at, end: at })));
                }
                row += match direction {
                    Direction::Forward => 1,
                    Direction::Backward => -1,
                };
            }
            Phase::Failed => {
                if lines.row(row).is_some_and(Row::starts_failed) {
                    let at = start_of(screens, row)?;
                    return Ok(MarkStep::Done(Some(TextRange { start: at, end: at })));
                }
                row -= 1;
            }
            Phase::Command if !is_prompt => row -= 1,
            Phase::Command => {
                // Row metadata cannot separate input and output sharing a prompt row.
                if has_mark(lines, row, MarkKinds::OUTPUT) {
                    return Ok(MarkStep::Done(None));
                }
                walk.phase = Phase::Output {
                    prompt: start_of(screens, row)?,
                    start: None,
                };
                row += 1;
            }
            Phase::Output { start, .. } => {
                if is_prompt {
                    return finish(screens, *start, row - 1);
                }
                if has_mark(lines, row, MarkKinds::OUTPUT) {
                    if start.is_some() {
                        return Ok(MarkStep::Done(None));
                    }
                    *start = Some(start_of(screens, row)?);
                }
                row += 1;
            }
        }
        if row < lines.top() || row > bottom {
            return match walk.phase {
                Phase::Prompt(_) | Phase::Failed | Phase::Command => Ok(MarkStep::Done(None)),
                Phase::Output { start, .. } => {
                    finish(screens, start, active_point(screens, walk.cursor)?.row)
                }
            };
        }
    }
    walk.next = start_of(screens, row)?;
    Ok(MarkStep::More(walk))
}

fn finish(screens: &Screens, start: Option<Position>, row: i64) -> Result<MarkStep, QueryError> {
    let Some(start) = start else {
        return Ok(MarkStep::Done(None));
    };
    let lines = Lines::new(&screens.active().grid);
    let first = active_point(screens, start)?.row;
    if row < first || !has_mark(lines, first, MarkKinds::OUTPUT) {
        return Ok(MarkStep::Done(None));
    }
    let end = to_position(
        screens,
        Point {
            row,
            col: lines.cols() - 1,
        },
    )?;
    Ok(MarkStep::Done(Some(TextRange { start, end })))
}
