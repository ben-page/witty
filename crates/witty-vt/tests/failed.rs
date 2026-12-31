//! A failed command's rows: marked when its failing exit status arrives, through scrolling, erasing, reflow and a
//! handoff, and found by `MarkQuery::PreviousFailed`.

use witty_vt::{MarkQuery, MarkStep, Row, Size, Terminal};

#[path = "support/common.rs"]
mod common;
#[path = "support/query.rs"]
mod support;

use common::{fed, feed};
use support::{at, p};

/// A prompt, `typed` at it, its output and its end with `status`, as Witty's own scripts report them.
fn command(typed: &str, output: &str, status: &str) -> String {
    format!(
        "\x1b]133;A;witty=n\x1b\\$ {typed}\r\n\x1b]133;C;witty=n\x1b\\{output}\x1b]133;D;{status};witty=n\x1b\\"
    )
}

const PROMPT: &str = "\x1b]133;A;witty=n\x1b\\$ ";

/// Each held row, oldest first: `F` starts a failed command, `f` goes on with one, `.` is any other row.
fn failed(t: &Terminal) -> String {
    let rows = t.grid().history().iter().chain(t.grid().rows());
    rows.map(|row: &Row| match (row.starts_failed(), row.is_failed()) {
        (true, true) => 'F',
        (false, true) => 'f',
        (false, false) => '.',
        (true, false) => '!',
    })
    .collect()
}

#[test]
fn the_mark_is_on_the_command_not_on_the_next_prompt() {
    let input = command("ls", "a\r\n", "0") + &command("make", "no rule\r\n", "2") + PROMPT;
    assert_eq!(failed(&fed(20, 6, 0, input)), "..F...");
}

#[test]
fn a_command_without_output_is_marked() {
    let input = command("false", "", "1") + &command("false", "", "1") + &command("true", "", "0");
    assert_eq!(failed(&fed(20, 5, 0, input + PROMPT)), "FF...");
}

#[test]
fn success_an_interrupt_and_an_unknown_status_are_not_failures() {
    for status in ["0", "130", "", "x"] {
        let t = fed(20, 4, 0, command("x", "", status) + PROMPT);
        assert_eq!(failed(&t), "....", "status {status:?}");
    }
    for status in ["1", "127", "137", "-1"] {
        let t = fed(20, 4, 0, command("x", "", status) + PROMPT);
        assert_eq!(failed(&t), "F...", "status {status:?}");
    }
}

#[test]
fn every_row_of_the_prompt_and_command_is_marked() {
    // A two-line prompt after a blank line, and a command that wraps and goes on past a line break.
    let typed = "\r\n~/site\r\n$ 0123456789\r\n> b";
    let input = format!("\x1b]133;A\x07{typed}\r\n\x1b]133;C\x07out\r\n\x1b]133;D;1\x07{PROMPT}");
    assert_eq!(failed(&fed(10, 9, 0, input)), ".Ffff....");
}

#[test]
fn a_program_that_marks_no_output_start_gets_its_prompt_row_marked() {
    let input = "\x1b]133;A\x07$ make\r\nerror\r\n\x1b]133;D;2\x07\x1b]133;A\x07$ ";
    assert_eq!(failed(&fed(20, 4, 0, input)), "F...");
}

#[test]
fn doubled_marks_count_once() {
    // fish 4 sends its own marks beside Witty's.
    let input = "\x1b]133;A\x07\x1b]133;A\x07$ x\r\n\x1b]133;C\x07\x1b]133;C\x07o\r\n\x1b]133;D;1\x07\x1b]133;D;1\x07";
    assert_eq!(failed(&fed(20, 4, 0, input.to_owned() + PROMPT)), "F...");
}

#[test]
fn a_prompt_redrawn_after_a_clear_still_marks_its_command() {
    // Ctrl+L: the shell clears and draws the prompt again without marking it.
    let mut t = fed(20, 4, 20, command("ls", "a\r\n", "0") + PROMPT);
    feed(
        &mut t,
        b"\x1b[H\x1b[2J$ false\r\n\x1b]133;C\x07\x1b]133;D;1\x07",
    );
    feed(&mut t, PROMPT.as_bytes());
    assert_eq!(failed(&t), "...F...");
}

#[test]
fn rows_erased_while_the_command_runs_are_not_marked() {
    for erase in ["\x1b[H\x1b[J", "\x1b[H\x1b[2J\x1b[3J", "\x1bc"] {
        let input = format!("\x1b]133;A\x07$ x\r\n\x1b]133;C\x07a\r\n{erase}b\r\n\x1b]133;D;1\x07");
        let t = fed(20, 4, 20, input + PROMPT);
        assert!(
            !failed(&t).contains(['F', 'f']),
            "{erase:?}: {}",
            failed(&t)
        );
    }
}

#[test]
fn erasing_a_marked_row_or_starting_a_prompt_on_it_clears_the_mark() {
    let marked = command("x", "", "1");
    for edit in ["\x1b[H\x1b[2K", "\x1b[H\x1b[J", "\x1b[H\x1b]133;A\x07$ "] {
        let t = fed(20, 4, 0, format!("{marked}{edit}"));
        assert_eq!(failed(&t), "....", "{edit:?}");
    }
}

#[test]
fn a_command_that_scrolled_into_history_is_marked_there() {
    let input = command("make", "1\r\n2\r\n3\r\n4\r\n5\r\n", "1") + PROMPT;
    assert_eq!(failed(&fed(20, 3, 20, &input)), "F......");
    // Its first row, then the whole of it, left the scrollback.
    let long = command("0123456789", "1\r\n2\r\n", "1") + PROMPT;
    assert_eq!(failed(&fed(10, 3, 1, &long)), "f...");
    assert_eq!(failed(&fed(10, 3, 0, &long)), "...");
}

#[test]
fn a_full_screen_program_that_fails_is_marked_on_the_main_screen() {
    let program = "\x1b[?1049h\x1b[2Jtext\x1b[?1049l";
    let mut t = fed(20, 4, 0, command("vi", program, "1") + PROMPT);
    assert_eq!(failed(&t), "F...");
    // A picker opened at the prompt clears its own screen, not the prompt's.
    feed(
        &mut t,
        b"\x1b[?1049h\x1b[2J\x1b[?1049lx\r\n\x1b]133;C\x07\x1b]133;D;1\x07",
    );
    feed(&mut t, PROMPT.as_bytes());
    assert_eq!(failed(&t), "FF..");
}

#[test]
fn the_mark_follows_a_resize() {
    let typed = "0123456789abcdef";
    // Marked before the resize.
    let mut t = fed(20, 5, 20, command(typed, "o\r\n", "1") + PROMPT);
    assert_eq!(failed(&t), "F....");
    t.resize(Size::new(8, 5));
    assert_eq!(failed(&t), "Fff...".get(..failed(&t).len()).unwrap());
    t.resize(Size::new(20, 5));
    assert!(failed(&t).starts_with("F.."), "{}", failed(&t));
    // Resized while the command runs.
    for cols in [8, 40] {
        let mut t = fed(12, 6, 20, format!("{PROMPT}{typed}\r\n\x1b]133;C\x07o\r\n"));
        t.resize(Size::new(cols, 6));
        feed(&mut t, format!("\x1b]133;D;1\x07{PROMPT}").as_bytes());
        let want = if cols == 8 { "Fff." } else { "F.." };
        assert!(failed(&t).starts_with(want), "{cols}: {}", failed(&t));
    }
}

#[test]
fn a_mark_from_a_running_command_survives_a_handoff() {
    let marked = command("false", "", "1") + &command("make", "e\r\n", "2") + PROMPT;
    let source = fed(20, 8, 0, marked + "sleep 9\r\n\x1b]133;C\x07");
    let mut target = fed(20, 8, 0, source.state_as_vt());
    assert_eq!(failed(&target), "FF......");
    feed(&mut target, format!("\x1b]133;D;1\x07{PROMPT}").as_bytes());
    assert_eq!(failed(&target), "FF.F....");
    // At a prompt, too: the next command is the one marked.
    let source = fed(20, 8, 0, command("false", "", "1") + PROMPT);
    let mut target = fed(20, 8, 0, source.state_as_vt());
    feed(
        &mut target,
        format!("x\r\n\x1b]133;C\x07\x1b]133;D;1\x07{PROMPT}").as_bytes(),
    );
    assert_eq!(failed(&target), "FF......");
}

#[expect(clippy::unwrap_used, reason = "a step that errs fails the test")]
fn previous(t: &Terminal, row: i64, budget: usize) -> Option<i64> {
    let mut step = t
        .mark_span(p(t, row, 0), MarkQuery::PreviousFailed, budget)
        .unwrap();
    for _ in 0..32 {
        match step {
            MarkStep::Done(found) => {
                return found.map(|range| {
                    assert_eq!(range.start, range.end);
                    at(t, range.start).0
                });
            }
            MarkStep::More(walk) => step = t.walk_marks(&walk, budget).unwrap(),
        }
    }
    panic!("a short grid must finish")
}

#[test]
fn previous_failed_skips_commands_that_succeeded() {
    let input = command("false", "", "1")
        + &command("0123456789", "e\r\n", "2")
        + &command("true", "", "0")
        + &command("sleep", "", "130")
        + PROMPT;
    let t = fed(10, 8, 0, input);
    assert_eq!(failed(&t), "FFf.....");
    for budget in [0, 1, 3, usize::MAX] {
        assert_eq!(previous(&t, 6, budget), Some(1), "from the prompt");
        assert_eq!(previous(&t, 2, budget), Some(1), "from its second row");
        assert_eq!(previous(&t, 1, budget), Some(0), "from itself");
        assert_eq!(previous(&t, 0, budget), None);
    }
}

#[test]
fn marking_a_command_in_history_is_reported_as_a_change() {
    let mut t = fed(
        20,
        3,
        20,
        format!("{PROMPT}x\r\n\x1b]133;C\x071\r\n2\r\n3\r\n"),
    );
    t.scroll_viewport(10);
    let mut rows = Vec::new();
    let now = std::time::Instant::now();
    let _ = t.take_damage(now, &mut rows);
    assert!(!t.take_damage(now, &mut rows).cursor_or_modes);
    feed(&mut t, b"\x1b]133;D;1\x07");
    assert!(t.take_damage(now, &mut rows).cursor_or_modes);
    assert!(t.viewport_row(0).unwrap().is_failed());
}
