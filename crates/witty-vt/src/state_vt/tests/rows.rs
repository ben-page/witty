//! Round trips of cells, text, tab starts and history rows.

use super::*;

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
fn overline_round_trips_in_history_on_screen_and_on_the_pen() {
    assert_round_trips(
        &small(),
        b"\x1b[53mhistory\x1b[55m\r\n2\r\n3\r\n4\r\n\x1b[4;9;53mscreen",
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
    use super::super::observe::assert_terminal_round_trips;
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
fn a_mark_after_a_scroll_under_a_pending_wrap_round_trips() {
    // `SU` keeps the pending wrap of `xyz` while its cell becomes the leading spacer of `ab中`; the mark that follows
    // has no character to attach to (#376).
    assert_round_trips(
        &Config::new(Size::new(3, 3)),
        "\x1b[2;1Hab中\x1b[1;1Hxyz\x1b[S\u{fe0f}".as_bytes(),
    );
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

/// Whether any row of `source`, history included, holds a tab start in its last column.
fn has_last_column_tab_start(source: &crate::Terminal) -> bool {
    let grid = source.grid();
    grid.history()
        .iter()
        .chain(grid.rows())
        .any(|row| row.cells().last().is_some_and(|cell| cell.is_tab_start()))
}

#[test]
fn a_tab_start_in_the_last_column_round_trips() {
    let config = small();
    // ICH moves the tab cell of `a\tx` to the last column, where no tab starts: on a row that ends there, one that
    // wraps, each with a wide character before it, and a wrapped row the stream scrolls into history.
    for input in [
        &b"a\tx\x1b[1;1H\x1b[8@"[..],
        b"a\txyz\x1b[1;1H\x1b[8@",
        "\u{4e2d}\t\x1b[1;1H\x1b[7@".as_bytes(),
        "\u{4e2d}\tyzw\x1b[1;1H\x1b[7@".as_bytes(),
        b"a\txyz\x1b[1;1H\x1b[8@\x1b[4;1H\n\n\n\n",
    ] {
        let source = terminal(&config, input);
        assert!(
            has_last_column_tab_start(&source),
            "the fixture holds a tab start in the last column: {}",
            input.escape_ascii()
        );
        assert_round_trips(&config, input);
    }
    // Two columns: the tab start is made in column 0, and the next row's wide character leaves a wrap pending.
    let narrow = Config::new(Size::new(2, 3));
    let input = "\tz\u{4e2d}\x1b[1;1H\x1b[@".as_bytes();
    assert!(has_last_column_tab_start(&terminal(&narrow, input)));
    assert_round_trips(&narrow, input);
    // The mask is the one-row screen's only: a tab start lost in the last column on a taller screen still differs.
    let (plain, tabbed) = (
        fed(&config, b"a\txy\x1b[1;1H\x1b[8@\x1b[1;10H \x1b[1;1H"),
        fed(&config, b"a\txy\x1b[1;1H\x1b[8@"),
    );
    assert_ne!(plain.primary, tabbed.primary);
}

#[test]
fn a_tab_start_moved_from_column_0_into_a_row_entered_over_a_leading_spacer_round_trips() {
    // Three columns: the tab start of row 2 is made in column 0, the first character the wrap from row 1 prints, so
    // that row's leading spacer needs the placeholder.
    let config = Config::new(Size::new(3, 3));
    let input = "\x1b[2;1H\t\x1b[2;1H\x1b[2@\x1b[1;1Hxy\u{4e2d}".as_bytes();
    let source = terminal(&config, input);
    assert!(
        source.grid().rows()[0].wraps() && source.grid().rows()[1].cells()[2].is_tab_start(),
        "the fixture wraps into a row with a tab start in its last column"
    );
    assert_round_trips(&config, input);
}

#[test]
fn a_tab_start_under_a_pending_wrap_round_trips_when_the_save_holds_the_cursor() {
    let config = small();
    // `ESC 8` puts the wrap back on a cell that ICH made a tab start since the save.
    let input = b"0123456789\x1b7\x1b[2K\x1b[1;1Ha\tx\x1b[1;1H\x1b[8@\x1b8";
    let source = terminal(&config, input);
    assert!(
        source.cursor().pending_wrap && source.grid().rows()[0].cells()[9].is_tab_start(),
        "the fixture's wrap is pending on a tab start"
    );
    assert_round_trips(&config, input);
}

#[test]
fn a_tab_start_under_a_pending_wrap_no_save_holds_is_not_compared() {
    // A new pen keeps the wrap pending and makes the save differ: the wrap is made by printing the cell again, which
    // clears the tab start (`docs/engineering/witty-vt/state-writer.md`); the wrap is kept.
    let config = small();
    let input = b"0123456789\x1b7\x1b[2K\x1b[1;1Ha\tx\x1b[1;1H\x1b[8@\x1b8\x1b[1m";
    let source = terminal(&config, input);
    assert!(
        source.cursor().pending_wrap && source.grid().rows()[0].cells()[9].is_tab_start(),
        "the fixture's wrap is pending on a tab start"
    );
    assert_round_trips(&config, input);
    // The mask is the cursor's cell only: a tab start lost in another row's last column still differs.
    let (plain, tabbed) = (
        fed(
            &config,
            b"\x1b[2;1Ha\txy\x1b[2;1H\x1b[8@\x1b[2;10H \x1b[1;10Hz",
        ),
        fed(&config, b"\x1b[2;1Ha\txy\x1b[2;1H\x1b[8@\x1b[1;10Hz"),
    );
    assert!(plain.cursor.pending_wrap);
    assert_ne!(plain.primary, tabbed.primary);
}

#[test]
fn a_tab_start_on_a_one_column_screen_is_not_compared() {
    use super::super::observe::assert_terminal_round_trips;
    // A shrink crops the alternate screen and leaves the tab start of `\t` in the only column, with no column to its
    // left to make it in (`docs/engineering/witty-vt/state-writer.md`).
    let mut source = terminal(&Config::new(Size::new(2, 3)), b"\x1b[?47h\t");
    source.resize(Size::new(1, 3));
    assert!(
        source.grid().rows()[0].cells()[0].is_tab_start(),
        "the fixture holds a tab start in the only column"
    );
    assert_terminal_round_trips(&source, b"");
}

#[test]
fn a_tab_start_in_the_last_column_of_a_wrapped_row_on_a_one_row_screen_is_not_compared() {
    use super::super::observe::assert_terminal_round_trips;
    // The row's tab start is moved into the last column from the next row, after its first character makes the
    // wrap; on a one-row screen that wrap has scrolled the row into history, out of reach
    // (`docs/engineering/witty-vt/state-writer.md`).
    let tall = small();
    let mut source = terminal(&tall, b"a\txyz\x1b[1;1H\x1b[8@\x1b[2;2H");
    source.resize(Size::new(10, 1));
    let row = source
        .grid()
        .history()
        .iter()
        .last()
        .expect("the resize pushes the wrapped row into history");
    assert!(
        row.wraps() && row.cells()[9].is_tab_start(),
        "the fixture holds a wrapped row with a tab start in its last column"
    );
    assert_terminal_round_trips(&source, b"");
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
