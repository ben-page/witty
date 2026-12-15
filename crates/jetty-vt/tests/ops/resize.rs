//! The text through a resize that changes the columns and the rows at once.

use jetty_vt::{Config, Size, Terminal};

use crate::common::{at, feed, history_text, rows, run};
use crate::shared::fed;

/// Three lines, the cursor home: at 4 columns they take five rows.
const LINES: &[u8] = b"abcdefgh\r\nijklmnop\r\nq\x1b[H";

#[test]
fn a_narrower_taller_screen_keeps_the_text_below_the_cursor() {
    let mut terminal = run(10, 3, LINES);
    terminal.resize(Size::new(4, 6));
    assert_eq!(rows(&terminal), ["abcd", "efgh", "ijkl", "mnop", "q", ""]);
    assert_eq!(history_text(&terminal), Vec::<String>::new());
    assert_eq!(at(&terminal), (0, 0, false));
}

#[test]
fn a_narrower_taller_screen_keeps_the_text_below_before_it_pulls_history() {
    let mut terminal = run(10, 3, &[b"one\r\ntwo\r\n", LINES].concat());
    assert_eq!(history_text(&terminal), ["one", "two"]);
    terminal.resize(Size::new(4, 6));
    assert_eq!(history_text(&terminal), ["one"]);
    assert_eq!(
        rows(&terminal),
        ["two", "abcd", "efgh", "ijkl", "mnop", "q"]
    );
    assert_eq!(at(&terminal), (1, 0, false));
}

#[test]
fn a_line_across_the_old_bottom_edge_stays_one_line() {
    let mut terminal = run(10, 3, LINES);
    terminal.resize(Size::new(4, 6));
    terminal.resize(Size::new(10, 6));
    assert_eq!(rows(&terminal), ["abcdefgh", "ijklmnop", "q", "", "", ""]);
}

#[test]
fn a_narrower_taller_screen_keeps_the_text_above_the_cursor_without_scrollback() {
    let mut config = Config::new(Size::new(10, 3));
    config.scrollback = 0;
    let mut terminal = Terminal::new(config);
    feed(&mut terminal, b"abcdefgh\r\nijklmnop\r\nq");
    terminal.resize(Size::new(4, 6));
    assert_eq!(rows(&terminal), ["abcd", "efgh", "ijkl", "mnop", "q", ""]);
    assert_eq!(at(&terminal), (4, 1, false));
}

#[test]
fn a_narrower_taller_screen_keeps_the_text_above_the_cursor_with_a_small_scrollback() {
    // A reflow keeps up to four caps of history, so one row of scrollback cannot hold the six rows the old screen
    // would have pushed.
    let mut terminal = fed(10, 3, 1, b"abcdefgh\r\nijklmnop\r\nq");
    terminal.resize(Size::new(2, 10));
    assert_eq!(
        rows(&terminal),
        ["ab", "cd", "ef", "gh", "ij", "kl", "mn", "op", "q", ""]
    );
    assert_eq!(history_text(&terminal), Vec::<String>::new());
    assert_eq!(at(&terminal), (8, 1, false));
}
