//! Round trips: a terminal's state, written as VT and fed to a fresh terminal, observes the same.

use super::observe::assert_round_trips;
use crate::config::{Config, Size};

#[test]
fn an_empty_terminal_round_trips() {
    assert_round_trips(&Config::new(Size::new(20, 5)), b"");
}

#[test]
fn plain_text_and_the_cursor_round_trip() {
    let config = Config::new(Size::new(20, 5));
    assert_round_trips(&config, b"hello\r\nworld");
    assert_round_trips(&config, b"hello\r\nworld\x1b[3;7H");
}

/// The configuration of the cell and row round trips: 10 columns, 4 rows, 6 rows of scrollback. Their inputs never
/// end with a wrap pending: the final cursor's pending wrap is Task 4's.
fn small() -> Config {
    let mut config = Config::new(Size::new(10, 4));
    config.scrollback = 6;
    config
}

#[test]
fn every_sgr_attribute_and_color_round_trips() {
    let config = small();
    // Bold, faint, italic, inverse, hidden, strike, then all at once.
    assert_round_trips(
        &config,
        b"\x1b[1mA\x1b[0;2mB\x1b[0;3mC\x1b[0;7mD\x1b[0;8mE\x1b[0;9mF\x1b[1;2;3;7;8;9mG\x1b[m",
    );
    // Every underline style, each with an RGB and an indexed underline color.
    assert_round_trips(
        &config,
        b"\x1b[4;58;2;1;2;3mA\x1b[58;5;200mB\x1b[4:2;58;2;4;5;6mC\x1b[58;5;9mD\
          \x1b[4:3;58;2;7;8;9mE\x1b[58;5;3mF\x1b[4:4;58;2;0;0;255mG\x1b[58;5;15mH\
          \x1b[4:5;58;2;255;0;0mI\x1b[58;5;0mJ\x1b[m\r\n",
    );
    // Slow and rapid blink; foregrounds default, indexed 0-7, 8-15 and 200, and RGB.
    assert_round_trips(
        &config,
        b"\x1b[5mA\x1b[6mB\x1b[0;31mC\x1b[91mD\x1b[38;5;8mE\x1b[38;5;200mF\x1b[38;2;10;20;30mG\x1b[39mH\x1b[m",
    );
    // Backgrounds default, indexed 0-7, 8-15 and 200, and RGB; a pen left set.
    assert_round_trips(
        &config,
        b"\x1b[41mA\x1b[101mB\x1b[48;5;15mC\x1b[48;5;200mD\x1b[48;2;1;2;3mE\x1b[49mF\
          \x1b[1;4:3;5;38;2;1;2;3;48;5;12;58;5;9mG",
    );
}

#[test]
fn links_round_trip() {
    let config = small();
    // A link with an id, then none, then one without an id across a styled run, left open on the pen.
    assert_round_trips(
        &config,
        b"\x1b]8;id=a;http://x\x1b\\ab\x1b]8;;\x1b\\c\x1b[1m\x1b]8;;http://y\x07d\x1b[mef",
    );
}

#[test]
fn wide_chars_and_their_spacers_round_trip() {
    let config = small();
    assert_round_trips(&config, "a中b".as_bytes());
    // The wide character does not fit in the last column: it wraps, leaving a leading spacer.
    assert_round_trips(&config, "abcdefghi中".as_bytes());
    // The same in color: the spacer takes the background, the character its whole pen.
    assert_round_trips(&config, "\x1b[44mabcdefghi\x1b[31m中\x1b[m".as_bytes());
    // The spacer stays when the character that wrapped is overwritten, by a narrow or another wide character.
    assert_round_trips(&config, "abcdefghi中\x1b[2;1Hx".as_bytes());
    assert_round_trips(
        &config,
        "\x1b[44mabcdefghi中\x1b[2;1H\x1b[42m中\x1b[m".as_bytes(),
    );
}

#[test]
fn a_leading_spacer_made_by_a_resize_round_trips() {
    use super::observe::assert_terminal_round_trips;
    // A reflow moves the wide character to the next row and leaves a leading spacer (#375).
    for input in ["abcdefgh\x1b[1m中\x1b[m", "abcdefgh\x1b[1;31;44m中\x1b[m"] {
        let mut source = crate::Terminal::new(small());
        source.feed(
            input.as_bytes(),
            std::time::Instant::now(),
            &mut crate::event::Discard,
        );
        source.resize(Size::new(9, 4));
        assert_terminal_round_trips(&source, input.as_bytes());
    }
}

#[test]
fn combining_marks_round_trip() {
    let config = small();
    assert_round_trips(&config, "e\u{301}".as_bytes());
    assert_round_trips(&config, "x\u{301}\u{302}\u{303}y".as_bytes());
    // On a wide character, and on the last column with a wrap pending.
    assert_round_trips(&config, "中\u{301}abcdefg\u{302}".as_bytes());
}

#[test]
fn wrapped_and_unwrapped_rows_round_trip() {
    let config = small();
    assert_round_trips(&config, b"abcdefghijklmnopqrstuvwxy\r\nshort");
    // A row that fills its width without wrapping, then one whose continuation holds only blanks.
    assert_round_trips(&config, b"abcdefghij\r\nklmnopqrst \x1b[2;1H");
}

#[test]
fn blank_cells_with_a_background_round_trip() {
    let config = small();
    // An erase with a colored pen, then spaces printed on a colored background.
    assert_round_trips(&config, b"x\r\n\x1b[44m\x1b[K\r\n\x1b[31;42m   \x1b[m");
    assert_round_trips(&config, b"\x1b[44m\x1b[K");
    // A wrap the target makes on its last row with a colored pen opens a colored row: the trailing blanks of the
    // source's row, opened mid-screen, are default.
    assert_round_trips(
        &config,
        b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\x1b[H\x1b[44mabcdefghijk\x1b[m",
    );
}

/// The text of `t` from its first history row to its last cell, as copy extracts it.
fn all_text(t: &crate::Terminal) -> String {
    use crate::{Point, TextProgress, TextShape};
    let size = t.size();
    let history = i64::try_from(t.grid().history().len()).unwrap_or(0);
    let from = t.position_at(Point {
        row: -history,
        col: 0,
    });
    let to = t.position_at(Point {
        row: i64::from(size.rows()) - 1,
        col: size.cols() - 1,
    });
    let (Some(mut from), Some(mut to)) = (from, to) else {
        panic!("the corners are on the screen");
    };
    let mut out = String::new();
    while let Ok(TextProgress::More { from: f, to: u }) =
        t.text(from, to, TextShape::Stream, 64, &mut out)
    {
        (from, to) = (f, u);
    }
    out
}

/// Asserts that `input` round trips and that the copy of its text does too.
#[track_caller]
fn assert_text_round_trips(config: &Config, input: &[u8]) {
    use crate::Terminal;
    use crate::event::Discard;
    assert_round_trips(config, input);
    let now = std::time::Instant::now();
    let mut source = Terminal::new(config.clone());
    source.feed(input, now, &mut Discard);
    let mut target = Terminal::new(config.clone());
    target.feed(&source.state_as_vt(), now, &mut Discard);
    assert_eq!(
        all_text(&source),
        all_text(&target),
        "input: {}",
        input.escape_ascii()
    );
}

#[test]
fn tab_start_cells_round_trip() {
    let config = small();
    let mut fixture = crate::Terminal::new(config.clone());
    fixture.feed(
        b"a\tb",
        std::time::Instant::now(),
        &mut crate::event::Discard,
    );
    assert!(
        all_text(&fixture).starts_with("a\tb"),
        "the fixture holds a tab"
    );
    assert_text_round_trips(&config, b"a\tb");
    // Two tabs, the second one column wide; a tab over colored blanks; a tab on a continuation row.
    assert_text_round_trips(&config, b"a\t\tb\r\n");
    assert_text_round_trips(&config, b"\x1b[44m\x1b[K\x1b[ma\tb");
    assert_text_round_trips(&config, b"abcdefghijk\tl");
}

#[test]
fn a_tab_start_in_the_last_column_is_not_compared() {
    use super::observe::observe;
    use crate::Terminal;
    use crate::event::Discard;
    let config = small();
    // ICH moves the tab cell of `a\tx` to the last column, where no tab can mark it again (ruling R11).
    let input = b"a\tx\x1b[1;1H\x1b[8@";
    let now = std::time::Instant::now();
    let mut source = Terminal::new(config.clone());
    source.feed(input, now, &mut Discard);
    assert!(
        source.grid().rows()[0].cells()[9].is_tab_start(),
        "the fixture holds a tab start in the last column"
    );
    assert_round_trips(&config, input);
    // The mask is the last column's only: a tab start lost mid-row still differs.
    let mut plain = Terminal::new(config.clone());
    plain.feed(b"a       x", now, &mut Discard);
    let mut tabbed = Terminal::new(config);
    tabbed.feed(b"a\tx", now, &mut Discard);
    assert_ne!(observe(&plain).primary, observe(&tabbed).primary);
}

#[test]
fn history_rows_round_trip() {
    let config = small();
    // Nine lines on a four-row screen: five in history.
    assert_round_trips(&config, b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9");
    // Twenty lines with six rows of scrollback: the oldest are evicted.
    let mut twenty = Vec::new();
    for n in 1..=20 {
        if n > 1 {
            twenty.extend_from_slice(b"\r\n");
        }
        twenty.extend_from_slice(format!("line {n}").as_bytes());
    }
    assert_round_trips(&config, &twenty);
    // A row that ends in a colored cell on the target's last row: the line feed after it opens a default row.
    assert_round_trips(&config, b"1\r\n2\r\n3\r\n\x1b[44m4\x1b[m\r\n5\r\n6");
    // A line that wraps from history onto the screen, and blank rows at the bottom.
    assert_round_trips(
        &config,
        b"1\r\n2\r\n3\r\nabcdefghijklmnopqrstuvwxyz\r\n\r\n\r\n\x1b[1;1H",
    );
}
