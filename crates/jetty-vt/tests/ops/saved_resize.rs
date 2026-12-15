//! The saved cursor through a resize: on the primary screen it follows its text.

use jetty_vt::{Size, Terminal};

use crate::common::{at, feed, history_text, rows, run};

/// A prompt below a line of text, at 10 columns or 5.
const PROMPT: &[u8] = b"abcdefgh\r\nprompt";

/// Resizes `terminal` through `sizes` (columns, rows), then feeds `restore`.
fn restored(mut terminal: Terminal, sizes: &[(u16, u16)], restore: &[u8]) -> Terminal {
    for &(cols, rows) in sizes {
        terminal.resize(Size::new(cols, rows));
    }
    feed(&mut terminal, restore);
    terminal
}

/// A terminal of `cols` x `rows` fed [`PROMPT`], then `save`.
fn prompt(cols: u16, rows: u16, save: &[u8]) -> Terminal {
    run(cols, rows, &[PROMPT, save].concat())
}

#[test]
fn the_1049_save_follows_its_text_through_a_narrowing() {
    let terminal = restored(prompt(10, 4, b"\x1b[?1049h"), &[(5, 4)], b"\x1b[?1049l");
    assert_eq!(rows(&terminal), ["abcde", "fgh", "promp", "t"]);
    assert_eq!(at(&terminal), (3, 1, false));
}

#[test]
fn every_save_form_follows_its_text() {
    let forms: [(&[u8], &[u8]); 3] = [
        (b"\x1b7", b"\x1b8"),
        (b"\x1b[s", b"\x1b[u"),
        (b"\x1b[?1048h", b"\x1b[?1048l"),
    ];
    for (save, restore) in forms {
        // The cursor leaves the saved place, so only the restore can put it there.
        let save = [save, b"\x1b[H"].concat();
        let terminal = restored(prompt(10, 4, &save), &[(5, 4)], restore);
        assert_eq!(at(&terminal), (3, 1, false), "{}", save.escape_ascii());
    }
}

#[test]
fn a_save_follows_its_text_through_a_widening() {
    let terminal = restored(prompt(5, 4, b"\x1b[?1049h"), &[(10, 4)], b"\x1b[?1049l");
    assert_eq!(rows(&terminal), ["abcdefgh", "prompt", "", ""]);
    assert_eq!(at(&terminal), (1, 6, false));
}

#[test]
fn narrowing_and_widening_back_returns_the_save() {
    let sizes = [(5, 4), (10, 4)];
    let terminal = restored(prompt(10, 4, b"\x1b[?1049h"), &sizes, b"\x1b[?1049l");
    assert_eq!(at(&terminal), (1, 6, false));
}

#[test]
fn a_save_whose_text_went_to_scrollback_is_on_the_first_row() {
    let terminal = run(10, 3, b"abc\x1b7defgh\r\nijklmnop\r\nqrstuvwx");
    let terminal = restored(terminal, &[(4, 3)], b"\x1b8");
    assert_eq!(history_text(&terminal), ["abcd", "efgh", "ijkl"]);
    assert_eq!(at(&terminal), (0, 3, false));
}

#[test]
fn a_save_follows_text_that_a_combined_resize_brings_back() {
    let terminal = run(10, 3, b"abcdefgh\r\nij\x1b7klmnop\r\nqrstuvwx");
    let terminal = restored(terminal, &[(4, 5)], b"\x1b8");
    assert_eq!(rows(&terminal), ["efgh", "ijkl", "mnop", "qrst", "uvwx"]);
    assert_eq!(at(&terminal), (1, 2, false));
}

#[test]
fn a_save_that_left_the_screen_stays_with_the_first_row() {
    let terminal = run(10, 3, b"abc\x1b7defgh\r\nijklmnop\r\nqrstuvwx");
    let terminal = restored(terminal, &[(4, 3), (4, 6)], b"\x1b8");
    // Row 0 of the first resize, moved down by the three rows pulled back.
    assert_eq!(at(&terminal), (3, 3, false));
}

#[test]
fn a_save_below_the_text_keeps_its_distance() {
    let terminal = run(10, 4, b"abcdefgh\x1b[3;3H\x1b7\x1b[1;1H");
    let terminal = restored(terminal, &[(5, 4)], b"\x1b8");
    assert_eq!(history_text(&terminal), Vec::<String>::new());
    assert_eq!(at(&terminal), (3, 2, false));
}

#[test]
fn a_save_below_the_text_keeps_its_distance_on_a_taller_screen() {
    let terminal = run(10, 4, b"abcdefgh\x1b[4;3H\x1b7\x1b[1;1H");
    let terminal = restored(terminal, &[(5, 6)], b"\x1b8");
    assert_eq!(at(&terminal), (4, 2, false));
}

#[test]
fn a_save_on_a_row_the_resize_dropped_is_on_the_last_row() {
    let terminal = run(10, 3, b"abcdefgh\r\nijklmnop\r\nq\x1b7\x1b[H");
    let terminal = restored(terminal, &[(4, 3)], b"\x1b8");
    assert_eq!(at(&terminal), (2, 1, false));
}

#[test]
fn a_save_past_its_lines_text_is_clamped() {
    let terminal = run(10, 3, b"ab\x1b[1;9H\x1b7\x1b[2;1H");
    let terminal = restored(terminal, &[(5, 3)], b"\x1b8");
    assert_eq!(at(&terminal), (0, 4, false));
}

#[test]
fn a_save_just_after_text_of_the_new_width_becomes_a_pending_wrap() {
    let terminal = restored(run(10, 3, b"abcde\x1b7\r\n"), &[(5, 3)], b"\x1b8");
    assert_eq!(at(&terminal), (0, 4, true));
}

#[test]
fn a_save_after_a_wide_character_moves_whole() {
    let text = "ab中cd\x1b7\r\n".as_bytes();
    let terminal = restored(run(6, 3, text), &[(3, 3)], b"\x1b8");
    assert_eq!(at(&terminal), (1, 1, false));
}

#[test]
fn a_save_follows_text_below_the_cursor_that_the_taller_screen_keeps() {
    let terminal = run(10, 3, b"abcdefgh\r\nijklmnop\r\nq\x1b7\x1b[H");
    let terminal = restored(terminal, &[(4, 6)], b"\x1b8");
    assert_eq!(rows(&terminal), ["abcd", "efgh", "ijkl", "mnop", "q", ""]);
    assert_eq!(at(&terminal), (4, 1, false));
}

#[test]
fn a_save_on_text_the_taller_screen_has_no_room_for_is_on_the_last_row() {
    let terminal = run(10, 3, b"abcdefgh\r\nijklmnop\r\nq\x1b7\x1b[H");
    let terminal = restored(terminal, &[(4, 4)], b"\x1b8");
    assert_eq!(rows(&terminal), ["abcd", "efgh", "ijkl", "mnop"]);
    assert_eq!(at(&terminal), (3, 1, false));
}
