//! Recording shell marks on rows.

use std::ops::RangeInclusive;

use crate::event::{MarkProtocol, ShellMark};
use crate::grid::{CommandRow, Grid, MarkKinds, Point, Row};
use crate::ops::Ctx;
use crate::state::{Stage, State};

/// The status a shell gives a command that Ctrl+C ended (128 + SIGINT). The user stopped it: it did not fail.
const INTERRUPTED: i32 = 130;

/// What a recognised mark does to the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MarkAction {
    kinds: MarkKinds,
    /// Whether to start a fresh line first, so the mark begins a row.
    fresh_line: bool,
    exit_status: Option<i32>,
}

impl MarkAction {
    fn new(kinds: MarkKinds) -> Self {
        Self {
            kinds,
            fresh_line: false,
            exit_status: None,
        }
    }
}

/// The action of `mark`, or `None` for a mark that changes no row.
fn classify(mark: &ShellMark) -> Option<MarkAction> {
    let action = match (mark.protocol, mark.kind) {
        (MarkProtocol::Osc133, b'A' | b'N') => MarkAction {
            fresh_line: true,
            ..MarkAction::new(MarkKinds::PROMPT)
        },
        (MarkProtocol::Osc133, b'P') => match mark.option(b"k") {
            None | Some(b"i") => MarkAction::new(MarkKinds::PROMPT),
            Some(_) => return None,
        },
        (MarkProtocol::Osc633, b'A') => MarkAction::new(MarkKinds::PROMPT),
        (_, b'B') => MarkAction::new(MarkKinds::INPUT),
        (_, b'C') => MarkAction::new(MarkKinds::OUTPUT),
        (protocol, b'D') => MarkAction {
            exit_status: exit_status(protocol, mark),
            ..MarkAction::new(MarkKinds::COMMAND_END)
        },
        _ => return None,
    };
    Some(action)
}

/// The exit status a command-end mark reports.
///
/// OSC 133 lets an `err=` option take precedence over the exit-code field: empty means success, any other
/// value reports an error, so a status of zero is never taken from an `err=` that names one.
fn exit_status(protocol: MarkProtocol, mark: &ShellMark) -> Option<i32> {
    let code = mark.fields.first().and_then(|field| parse_status(field));
    if protocol == MarkProtocol::Osc633 {
        return code;
    }
    match mark.option(b"err") {
        None => code,
        Some(b"") => Some(0),
        Some(err) => parse_status(err)
            .filter(|&status| status != 0)
            .or(code.filter(|&status| status != 0)),
    }
}

fn parse_status(field: &[u8]) -> Option<i32> {
    std::str::from_utf8(field).ok()?.parse().ok()
}

/// Records `mark` on the cursor's row, after a fresh line for the marks that start a prompt.
pub(crate) fn record(ctx: &mut Ctx<'_>, mark: &ShellMark) {
    // A handoff can flag a row even without shell marks. It can never clear the flag.
    if mark.protocol == MarkProtocol::Osc633
        && mark.kind == b'P'
        && mark
            .fields
            .first()
            .is_some_and(|field| field == b"WittyElsewhere=1")
    {
        let screen = ctx.screen();
        screen.grid.row_mut(screen.cursor.row()).set_elsewhere(true);
        return;
    }
    if let Some(command) = replayed_failure(mark) {
        let screen = ctx.screen();
        let row = i64::from(screen.cursor.row());
        screen.grid.set_command(row, command);
        // That command ended: the output mark replayed after it must not start it again.
        ctx.state.command.stage = Stage::None;
        return;
    }
    let Some(action) = classify(mark) else {
        return;
    };
    let cwd = ctx.state.cwd.clone();
    let screen = ctx.screen();
    if action.fresh_line && (screen.cursor.col() != 0 || screen.cursor.pending_wrap()) {
        screen.carriage_return();
        super::graphics::motion::linefeed(ctx);
    }
    let screen = ctx.screen();
    let row = screen.grid.row_mut(screen.cursor.row());
    row.set_marks(row.marks() | action.kinds);
    row.set_cwd(cwd);
    if action.kinds.contains(MarkKinds::COMMAND_END) {
        row.set_exit_status(action.exit_status);
    }
    follow_command(ctx.state, mark, action);
}

/// What a handoff says its row is to a failed command: `633;P;WittyFailed=1` for the first row of one, `=2` for a
/// later one.
fn replayed_failure(mark: &ShellMark) -> Option<CommandRow> {
    if mark.protocol != MarkProtocol::Osc633 || mark.kind != b'P' {
        return None;
    }
    let failed = CommandRow::LINE | CommandRow::FAILED;
    match mark.fields.first()?.as_slice() {
        b"WittyFailed=1" => Some(failed | CommandRow::FIRST),
        b"WittyFailed=2" => Some(failed),
        _ => None,
    }
}

/// Follows the shell's command from its prompt to its end, and marks its rows if it failed.
///
/// A command's rows are walked at most twice after each prompt, so the work is bounded by the text the program sent.
fn follow_command(state: &mut State, mark: &ShellMark, action: MarkAction) {
    let row = i64::from(state.screens.active().cursor.row());
    if action.kinds.contains(MarkKinds::PROMPT) {
        let grid = &mut state.screens.active_mut().grid;
        grid.set_command(row, CommandRow::empty());
        let start = state.screens.position_at(Point { row, col: 0 });
        state.command.stage = start.map_or(Stage::None, Stage::Prompt);
    } else if action.kinds.contains(MarkKinds::OUTPUT) {
        start_command(state, row);
    } else if action.kinds.contains(MarkKinds::COMMAND_END) {
        if mark.option(b"WittyRow") == Some(b"1") {
            state.command.stage = Stage::None;
        } else {
            let failed = action
                .exit_status
                .is_some_and(|status| status != 0 && status != INTERRUPTED);
            end_command(state, row, failed);
        }
    }
}

/// The command typed at the current prompt starts its output on `row`: notes which rows it was typed on, so that a
/// row erased while it runs is not marked when it ends.
fn start_command(state: &mut State, row: i64) {
    let prompt = match state.command.stage {
        Stage::Prompt(at) => state.screens.locate(at).map(|at| at.row),
        Stage::Redrawn => None,
        // Another integration's mark for the same command, or output with no prompt.
        Stage::None | Stage::Running(_) => return,
    };
    // The command line ended with a line break, unless the mark came before it.
    let last = row - i64::from(state.screens.active().cursor.col() == 0);
    let grid = &mut state.screens.active_mut().grid;
    let Some(rows) = command_rows(grid, prompt, last, row) else {
        state.command.stage = Stage::None;
        return;
    };
    let (first, last) = (*rows.start(), *rows.end());
    for at in rows {
        let start = if at == first {
            CommandRow::FIRST
        } else {
            CommandRow::empty()
        };
        grid.set_command(at, CommandRow::LINE | start);
    }
    // The row's end: after a reflow it is on the last row the text went to.
    let col = grid.size().cols() - 1;
    let end = state.screens.position_at(Point { row: last, col });
    state.command.stage = end.map_or(Stage::None, Stage::Running);
}

/// The rows of the command line that ends on row `last`, less the blank ones a prompt starts with. It starts at
/// `prompt`; when that is not a prompt above the output on `row` (the shell drew it again after a clear), at the
/// start of the last row's line, looked for on the screen only.
fn command_rows(
    grid: &Grid,
    prompt: Option<i64>,
    last: i64,
    row: i64,
) -> Option<RangeInclusive<i64>> {
    let is_prompt = |&at: &i64| {
        at <= row
            && grid
                .row_at(at)
                .is_some_and(|row| row.marks().contains(MarkKinds::PROMPT))
    };
    let (mut first, last) = match prompt.filter(is_prompt) {
        Some(prompt) => (prompt, last.max(prompt)),
        None if last < 0 => return None,
        None => {
            let wraps = |at: i64| grid.row_at(at).is_some_and(Row::wraps);
            let start = (1..=last).rev().find(|&at| !wraps(at - 1));
            (start.unwrap_or(0), last)
        }
    };
    let blank = |at| grid.row_at(at).is_none_or(|row| row.occupied_len() == 0);
    while first < last && blank(first) {
        first += 1;
    }
    Some(first..=last)
}

/// The current command ended, its status reported on `row`.
fn end_command(state: &mut State, row: i64, failed: bool) {
    let (at, runs) = match state.command.stage {
        Stage::Prompt(at) => (at, false),
        Stage::Running(at) => (at, true),
        Stage::None | Stage::Redrawn => return,
    };
    let place = state.screens.locate(at).map(|at| at.row);
    // A command ends below the row it was typed on: this end is of the command before the prompt.
    if place.is_some_and(|at| at >= row) {
        return;
    }
    state.command.stage = Stage::None;
    let Some(mut at) = place.filter(|_| failed) else {
        return;
    };
    let grid = &mut state.screens.active_mut().grid;
    if !runs {
        // The shell never said where the output starts, so only the prompt's row is known.
        grid.set_command(at, CommandRow::LINE | CommandRow::FIRST);
    }
    while let Some(command) = grid.row_at(at).map(Row::command)
        && command.contains(CommandRow::LINE)
    {
        grid.set_command(at, command | CommandRow::FAILED);
        if command.contains(CommandRow::FIRST) {
            break;
        }
        at -= 1;
    }
    state.command.marked += 1;
}

/// The active screen's display was cleared. At a prompt, the shell draws the prompt again without marking it.
pub(crate) fn display_cleared(state: &mut State) {
    if let Stage::Prompt(at) = state.command.stage
        && at.screen() == state.screens.kind()
    {
        state.command.stage = Stage::Redrawn;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::MarkProtocol;

    fn mark(protocol: MarkProtocol, kind: u8, fields: &[&str]) -> ShellMark {
        ShellMark {
            protocol,
            kind,
            fields: fields.iter().map(|f| f.as_bytes().to_vec()).collect(),
        }
    }

    fn kinds(protocol: MarkProtocol, kind: u8, fields: &[&str]) -> Option<(MarkKinds, bool)> {
        classify(&mark(protocol, kind, fields)).map(|a| (a.kinds, a.fresh_line))
    }

    fn status(protocol: MarkProtocol, fields: &[&str]) -> Option<i32> {
        classify(&mark(protocol, b'D', fields)).and_then(|a| a.exit_status)
    }

    const P133: MarkProtocol = MarkProtocol::Osc133;
    const P633: MarkProtocol = MarkProtocol::Osc633;

    #[test]
    fn prompt_kinds() {
        let prompt = |fresh| Some((MarkKinds::PROMPT, fresh));
        assert_eq!(kinds(P133, b'A', &[]), prompt(true));
        assert_eq!(kinds(P133, b'N', &[]), prompt(true));
        assert_eq!(kinds(P633, b'A', &[]), prompt(false));
        assert_eq!(kinds(P133, b'P', &[]), prompt(false));
        assert_eq!(kinds(P133, b'P', &["k=i"]), prompt(false));
        for k in ["k=c", "k=r", "k=s"] {
            assert_eq!(kinds(P133, b'P', &[k]), None, "{k}");
        }
    }

    #[test]
    fn input_output_and_end() {
        for protocol in [P133, P633] {
            assert_eq!(kinds(protocol, b'B', &[]), Some((MarkKinds::INPUT, false)));
            assert_eq!(kinds(protocol, b'C', &[]), Some((MarkKinds::OUTPUT, false)));
            assert_eq!(
                kinds(protocol, b'D', &[]),
                Some((MarkKinds::COMMAND_END, false))
            );
        }
    }

    #[test]
    fn exit_status() {
        let cases: [(&[&str], Option<i32>); 10] = [
            (&["0"], Some(0)),
            (&["127"], Some(127)),
            (&[], None),
            (&["abc"], None),
            (&["1", "err="], Some(0)),
            (&["0", "err=2"], Some(2)),
            (&["3", "err=oops"], Some(3)),
            (&["0", "err=oops"], None),
            (&["0", "err=0"], None),
            (&["aid=1"], None),
        ];
        for (fields, expected) in cases {
            assert_eq!(status(P133, fields), expected, "133 {fields:?}");
        }
        assert_eq!(status(P633, &["2"]), Some(2));
        assert_eq!(status(P633, &[]), None);
    }

    #[test]
    fn other_kinds_record_nothing() {
        for &kind in b"LIZ" {
            assert_eq!(kinds(P133, kind, &[]), None);
        }
        for &kind in b"EP" {
            assert_eq!(kinds(P633, kind, &[]), None);
        }
    }
}
