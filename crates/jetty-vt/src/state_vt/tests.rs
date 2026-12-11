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
/// end with a wrap pending: the final cursor's pending wrap has its own test.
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
    // clears the tab start (`docs/engineering/jetty-vt.md` § The state writer); the wrap is kept.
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
    use super::observe::assert_terminal_round_trips;
    // A shrink crops the alternate screen and leaves the tab start of `\t` in the only column, with no column to its
    // left to make it in (`docs/engineering/jetty-vt.md` § The state writer).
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
    use super::observe::assert_terminal_round_trips;
    // The row's tab start is moved into the last column from the next row, after its first character makes the
    // wrap; on a one-row screen that wrap has scrolled the row into history, out of reach
    // (`docs/engineering/jetty-vt.md` § The state writer).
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

/// What `input`, fed to a terminal built from `config`, observes: for checking that a fixture holds what its round
/// trip is about.
fn fed(config: &Config, input: &[u8]) -> super::observe::Observed {
    let mut source = crate::Terminal::new(config.clone());
    source.feed(input, std::time::Instant::now(), &mut crate::event::Discard);
    super::observe::observe(&source)
}

#[test]
fn links_with_and_without_ids_round_trip() {
    let config = small();
    // Two links to one URI with different ids, the second across a wrap, then the URI with no id.
    let input = b"\x1b]8;id=1;http://x\x1b\\abc\x1b]8;id=2;http://x\x1b\\defghijk\
                  \x1b]8;;http://x\x1b\\lm\x1b]8;;\x1b\\n\r\n";
    let rows = fed(&config, input).primary.rows;
    let id = |row: usize, col: usize| {
        let link = rows[row].cells[col]
            .style
            .link
            .as_ref()
            .expect("a linked cell");
        (link.id.clone(), link.uri.as_str())
    };
    assert_eq!(id(0, 2), (Some(b"1".to_vec()), "http://x"));
    assert_eq!(id(0, 9), (Some(b"2".to_vec()), "http://x"));
    assert_eq!(id(1, 0), (Some(b"2".to_vec()), "http://x"));
    assert_eq!(id(1, 2), (None, "http://x"));
    assert!(rows[0].wraps, "the fixture's second link spans a wrap");
    assert_round_trips(&config, input);
}

#[test]
fn marks_exit_status_and_cwd_stamps_round_trip() {
    use crate::grid::MarkKinds;
    let config = small();
    let input =
        b"\x1b]7;file://host/a\x1b\\\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\ls\x1b]133;C\x1b\\\r\n\
                  out\r\n\x1b]133;D;3\x1b\\\x1b]7;file://host/b\x1b\\\x1b]133;A\x1b\\$ ";
    let source = fed(&config, input);
    let rows = &source.primary.rows;
    assert_eq!(
        rows[0].marks,
        MarkKinds::PROMPT | MarkKinds::INPUT | MarkKinds::OUTPUT
    );
    assert_eq!(rows[0].cwd.as_deref(), Some(&b"file://host/a"[..]));
    assert_eq!(rows[2].marks, MarkKinds::COMMAND_END | MarkKinds::PROMPT);
    assert_eq!(rows[2].exit_status, Some(3));
    assert_eq!(source.cwd.as_deref(), Some(&b"file://host/b"[..]));
    assert_round_trips(&config, input);
    // A row stamped with no folder after a stamped row (an empty OSC 7 forgets it); a command end with no status, a
    // negative status and one from `err=`; the final folder unknown.
    assert_round_trips(
        &config,
        b"\x1b]7;file://host/a\x07\x1b]133;A\x07$\r\n\x1b]7;\x07\x1b]133;D\x07\x1b]133;A\x07$\r\n\
          \x1b]133;D;-2\x07\r\n\x1b]7;file://host/c\x07\x1b]133;D;1;err=\x07\x1b]7;\x07",
    );
    // A stamp at the folder's byte limit, and one over it, which leaves the folder unknown.
    for len in [crate::state::MAX_CWD_BYTES, crate::state::MAX_CWD_BYTES + 1] {
        let stamped = [
            &b"\x1b]7;"[..],
            &vec![b'f'; len],
            b"\x07\x1b]133;A\x07$\r\n",
        ]
        .concat();
        assert_round_trips(&config, &stamped);
    }
    // A folder with no mark: only the terminal's cwd holds it.
    assert_round_trips(&config, b"x\x1b]7;file://host/d\x07");
    // Marks in history, stamped with different folders.
    assert_round_trips(
        &config,
        b"\x1b]7;file://h/1\x07\x1b]133;A\x07a\r\n\x1b]7;file://h/2\x07\x1b]133;A\x07b\r\n\
          \x1b]133;C\x07c\r\nd\r\ne\r\nf\r\n\x1b]133;D;0\x07",
    );
}

#[test]
fn a_mark_on_a_row_whose_prompt_starts_mid_row_round_trips() {
    use crate::grid::MarkKinds;
    let config = small();
    // `OSC 133 A` after "xx" starts a fresh line: the prompt's mark is on the second row.
    let input = b"xx\x1b]133;A\x1b\\$ ";
    let rows = fed(&config, input).primary.rows;
    assert_eq!(
        (rows[0].marks, rows[1].marks),
        (MarkKinds::empty(), MarkKinds::PROMPT)
    );
    assert_round_trips(&config, input);
    // Marks on continuation rows: a mark written while the cursor is on a row the previous row wraps into.
    let input = b"\x1b]133;A\x07$ 0123456789ab\x1b]133;B\x07c";
    let rows = fed(&config, input).primary.rows;
    assert!(rows[0].wraps && rows[1].marks == MarkKinds::INPUT);
    assert_round_trips(&config, input);
    // A marked row that becomes a continuation row when the cursor goes up and prints past the edge of the row
    // above.
    let input = b"\x1b]133;A\x07$\r\n\x1b]133;D;0\x07done\x1b[1;10Hzq\r\n";
    let rows = fed(&config, input).primary.rows;
    assert!(rows[0].wraps && rows[1].marks == MarkKinds::COMMAND_END);
    assert_round_trips(&config, input);
    // The same into a row that a wide character wraps into, leaving a leading spacer.
    assert_round_trips(
        &config,
        "\x1b]133;A\x07$\r\n\x1b]133;C\x07done\x1b[1;10H中\r\n".as_bytes(),
    );
    // A mark while a wrap is pending in the last column stays on that row; an `OSC 133 A` there opens a new row.
    assert_round_trips(&config, b"0123456789\x1b]133;B\x07\r\n");
    assert_round_trips(&config, b"0123456789\x1b]133;A\x07$");
}

#[test]
fn titles_and_the_title_stack_round_trip() {
    let config = small();
    let input = b"\x1b]2;one\x07\x1b]1;icon\x07\x1b[22t\x1b]2;two\x07";
    let titles = fed(&config, input).titles;
    assert_eq!(
        (titles.title.as_deref(), titles.stack.len()),
        (Some("two"), 1)
    );
    assert_round_trips(&config, input);
    // A stack entry with no title, an icon name reset, a title in UTF-8 and one that was invalid.
    assert_round_trips(
        &config,
        b"\x1b]1;i\x07\x1b[22t\x1b]0;caf\xc3\xa9\x07\x1b[22t\x1b]1;\x07\x1b]2;a\xffb\x07",
    );
    // The stack at its depth: eleven pushes keep the newest ten.
    let mut deep = Vec::new();
    for n in 0..=crate::state::TITLE_STACK_DEPTH {
        deep.extend_from_slice(format!("\x1b]2;t{n}\x07\x1b[22t").as_bytes());
    }
    assert_eq!(
        fed(&config, &deep).titles.stack.len(),
        crate::state::TITLE_STACK_DEPTH
    );
    assert_round_trips(&config, &deep);
    // A title cut at its byte limit.
    let long = [
        &b"\x1b]2;"[..],
        &[b'a'; 2 * crate::state::MAX_TITLE_BYTES],
        b"\x07",
    ]
    .concat();
    assert_round_trips(&config, &long);
}

/// The DEC modes carried with the alternate screen, not with the shared modes.
fn is_alternate_screen_mode(mode: crate::DecMode) -> bool {
    use crate::DecMode;
    matches!(
        mode,
        DecMode::AltScreen47 | DecMode::AltScreen1047 | DecMode::AltScreen1049
    )
}

#[test]
fn every_dec_mode_round_trips() {
    use crate::DecMode;
    let config = small();
    let modes = DecMode::ALL
        .into_iter()
        .filter(|mode| !is_alternate_screen_mode(*mode));
    let mut all = Vec::new();
    for mode in modes {
        let n = mode.number();
        for set in ['h', 'l'] {
            assert_round_trips(&config, format!("\x1b[?{n}{set}").as_bytes());
            // After text that wraps and a line that does not, the cursor mid-row.
            let input = format!("abcdefghijklm\r\nxy\x1b[?{n}{set}");
            assert_round_trips(&config, input.as_bytes());
        }
        all.push(n.to_string());
    }
    let all = all.join(";");
    assert_round_trips(&config, format!("ab\r\ncd\x1b[?{all}h").as_bytes());
    assert_round_trips(&config, format!("ab\r\ncd\x1b[?{all}l").as_bytes());
}

#[test]
fn ansi_modes_round_trip() {
    let config = small();
    for modes in ["4", "20", "4;20"] {
        // Set after text: the rows must print as they did, not inserted or with line feeds returning the carriage.
        assert_round_trips(&config, format!("abc\r\ndef\x1b[{modes}h").as_bytes());
        assert_round_trips(
            &config,
            format!("abcdefghijkl\r\nxyz\x1b[1;2H\x1b[{modes}h").as_bytes(),
        );
    }
}

#[test]
fn mouse_tracking_and_encoding_round_trip() {
    let config = small();
    for tracking in ["", "\x1b[?9h", "\x1b[?1000h", "\x1b[?1002h", "\x1b[?1003h"] {
        for encoding in ["", "\x1b[?1005h", "\x1b[?1006h"] {
            assert_round_trips(&config, format!("{tracking}{encoding}").as_bytes());
        }
    }
}

#[test]
fn keypad_and_modify_other_keys_round_trip() {
    let config = small();
    for keypad in ["", "\x1b=", "\x1b=\x1b>"] {
        for level in ["", "\x1b[>4;1m", "\x1b[>4;2m", "\x1b[>4;2m\x1b[>4m"] {
            assert_round_trips(&config, format!("{keypad}{level}").as_bytes());
        }
    }
}

#[test]
fn cursor_style_round_trips() {
    let config = small();
    for ps in 0..=6 {
        assert_round_trips(&config, format!("\x1b[{ps} q").as_bytes());
        // `?12` sets the blink and keeps the shape; resetting it keeps the shape too.
        assert_round_trips(&config, format!("\x1b[{ps} q\x1b[?12h").as_bytes());
        assert_round_trips(&config, format!("\x1b[{ps} q\x1b[?12l").as_bytes());
    }
}

#[test]
fn pending_wrap_round_trips() {
    let config = small();
    let input = b"0123456789";
    let source = fed(&config, input);
    assert!(
        source.cursor.pending_wrap,
        "the fixture leaves a wrap pending"
    );
    assert_round_trips(&config, input);
    // On a wide character's spacer, with combining marks, in a colored or linked cell under another pen.
    assert_round_trips(&config, "01234567中".as_bytes());
    assert_round_trips(&config, "01234567中\u{301}".as_bytes());
    assert_round_trips(&config, "012345678e\u{301}\u{302}".as_bytes());
    assert_round_trips(&config, b"012345678\x1b[1;44mx\x1b[0;31m");
    assert_round_trips(&config, b"012345678\x1b]8;id=k;http://x\x07x\x1b]8;;\x07");
    // On a row above the last and on a row that wraps, then with each setting written after it.
    assert_round_trips(&config, b"abc\r\n\r\n\x1b[2;1H0123456789");
    assert_round_trips(&config, b"abcdefghijklmnopqrst");
    for after in [
        "\x1b)0\x0e",
        "\x1b(0",
        "\x1b[?7l",
        "\x1b[4h",
        "\x1b[20h",
        "\x1b[1;31m",
        "\x1b]8;;http://y\x07",
        "\x1b[3 q",
        "\x1b[?1h",
    ] {
        assert_round_trips(&config, format!("0123456789{after}").as_bytes());
    }
    // A line-drawing character printed under DEC graphics, left pending in that set.
    assert_round_trips(&config, b"\x1b(0012345678q");
    // Inside the margins under origin mode.
    assert_round_trips(&config, b"\x1b[2;3r\x1b[?6h\x1b[2;1H0123456789");
}

#[test]
fn margins_and_origin_mode_round_trip() {
    let config = small();
    let input = b"a\r\nb\r\nc\r\nd\x1b[2;4r\x1b[?6h\x1b[2;3H";
    let source = fed(&config, input);
    assert_eq!(
        (source.cursor.row, source.cursor.col),
        (2, 2),
        "the fixture's cursor is relative to the top margin"
    );
    assert_round_trips(&config, input);
    // Margins without origin mode, the cursor outside them; origin mode without margins.
    assert_round_trips(&config, b"abc\x1b[2;3r\x1b[4;5H");
    assert_round_trips(&config, b"abc\x1b[?6h\x1b[3;5H");
    // The bottom margin only, and the cursor on it under origin mode.
    assert_round_trips(&config, b"\x1b[1;2r\x1b[?6h\x1b[5;7Hx");
}

#[test]
fn tab_stops_round_trip() {
    let config = small();
    let input = b"\x1b[3g\x1b[4G\x1bH\x1b[8G\x1bH\x1b[1G";
    let tabs = fed(&config, input).tabs;
    assert_eq!(
        (tabs.stops, tabs.defaults_beyond),
        (vec![3, 7], false),
        "the fixture holds two stops and no defaults"
    );
    assert_round_trips(&config, input);
    // A default stop cleared and one added, the defaults kept beyond; every stop cleared.
    let wide = Config::new(Size::new(30, 3));
    assert_round_trips(&wide, b"\x1b[9G\x1b[g\x1b[4G\x1bH\x1b[1G");
    assert_round_trips(&wide, b"\x1b[3g");
    // A tab in the text, written under the default stops, then stops that would move it: the stops are written after
    // the rows.
    assert_text_round_trips(&wide, b"a\tb\x1b[3g\x1b[3G\x1bH\x1b[1;5H");
}

/// No VT sequence addresses a column past the width, so a stop there is not carried: it survives a shrink in the
/// source and is lost in the target, and the two differ once both grow back.
#[test]
fn a_tab_stop_cleared_past_the_width_is_not_carried() {
    use super::observe::{assert_terminal_round_trips, observe};
    let config = Config::new(Size::new(20, 3));
    // Clears the default stop at column 16, then shrinks past it.
    let input = b"\x1b[17G\x1b[g";
    let mut source = terminal(&config, input);
    source.resize(Size::new(10, 3));
    let mut target = assert_terminal_round_trips(&source, input);
    source.resize(Size::new(20, 3));
    target.resize(Size::new(20, 3));
    assert_eq!(observe(&source).tabs.stops, [8]);
    assert_eq!(observe(&target).tabs.stops, [8, 16]);
}

#[test]
fn charsets_round_trip() {
    let config = small();
    assert_round_trips(&config, b"\x1b)0\x0e");
    assert_round_trips(&config, b"\x1b(0");
    // With text printed through them, and the set left in GL.
    assert_round_trips(&config, b"\x1b)0\x0eqx\x0fqx\x0e");
    assert_round_trips(&config, b"\x1b(0lqk\r\nx x\x1b(B\x1b)0");
}

#[test]
fn the_saved_cursor_round_trips() {
    let config = small();
    // Pen, pending wrap, charsets and origin mode saved by ESC 7 inside margins, then every one changed.
    let input = b"\x1b[2;4r\x1b[?6h\x1b[2;1H\x1b[1;31m0123456789\x1b)0\x0e\x1b7\
                  \x1b[m\x0f\x1b(B\x1b[?6l\x1b[r\x1b[4;2Hz";
    let saved = fed(&config, input)
        .primary
        .saved
        .expect("the fixture saves the cursor");
    assert!(saved.origin && saved.cursor.pending_wrap && saved.charsets.gl == 1);
    assert_eq!((saved.cursor.row, saved.cursor.col), (2, 9));
    assert_round_trips(&config, input);
    // A plain save; a soft reset's default save; a save on a wide character's spacer.
    assert_round_trips(&config, b"ab\x1b[2;3H\x1b7\x1b[1;1H");
    assert_round_trips(&config, b"ab\x1b[!p");
    assert_round_trips(&config, "01234567中\x1b7\r\n".as_bytes());
    // Mode ?1048 saves the cursor when set, so the writer saves with it; reset, it restores it and the save stays.
    assert_round_trips(&config, b"ab\x1b[?1048h\r\ncd");
    assert_round_trips(
        &config,
        b"ab\x1b7\x1b[2;2H\x1b[?1048h\x1b[3;3H\x1b7\x1b[4;4H",
    );
    assert_round_trips(&config, b"ab\x1b[?1048h\x1b[2;2H\x1b[?1048l");
    // A linked pen saved.
    assert_round_trips(
        &config,
        b"\x1b]8;;http://s\x07\x1b[4m\x1b7\x1b]8;;\x07\x1b[m",
    );
}

#[test]
fn the_pen_and_open_link_round_trip() {
    let config = small();
    assert_round_trips(
        &config,
        b"ab\x1b[1;4:3;38;2;1;2;3;48;5;100m\x1b]8;id=x;http://a\x1b\\",
    );
    assert_round_trips(&config, b"ab\x1b]8;;http://a\x07\x1b[2;5H");
}

#[test]
fn the_kitty_stack_round_trips() {
    let config = small();
    let input = b"\x1b[>1u\x1b[>3u\x1b[=5u";
    let kitty = fed(&config, input).primary.kitty;
    assert_eq!(
        (
            kitty.current.bits(),
            kitty.saved.iter().map(|f| f.bits()).collect::<Vec<_>>()
        ),
        (5, vec![0, 1]),
        "the fixture holds two pushed sets"
    );
    assert_round_trips(&config, input);
    assert_round_trips(&config, b"\x1b[=5u");
    assert_round_trips(&config, b"\x1b[=1u\x1b[>2u\x1b[>0u");
    // The stack at its depth, after a drop.
    let mut deep = Vec::new();
    for n in 1..=10 {
        deep.extend_from_slice(format!("\x1b[>{n}u").as_bytes());
    }
    assert_round_trips(&config, &deep);
}

#[test]
fn a_pending_wrap_on_a_leading_spacer_round_trips() {
    use crate::grid::CellKind;
    let config = small();
    // A save at a pending wrap, then a wide character wraps off that row and leaves a leading spacer under it; on
    // either screen, and saved by `?1048h` as well as by `ESC 7`.
    let fixture = "\x1b)00123456789\x1b7\x0e\x1bM\u{4e2d}\x1b[5B".as_bytes();
    for prefix in [&b""[..], b"\x1b[?47h", b"\x1b[?1048h"] {
        let input = [prefix, fixture].concat();
        let source = fed(&config, &input);
        let screen = if prefix == b"\x1b[?47h" {
            &source.alternate
        } else {
            &source.primary
        };
        let saved = screen.saved.as_ref().expect("the fixture saves the cursor");
        let cell = &screen.rows[usize::from(saved.cursor.row)].cells[usize::from(saved.cursor.col)];
        assert!(
            saved.cursor.pending_wrap && cell.kind == CellKind::LeadingSpacer,
            "the fixture's save is a pending wrap on a leading spacer"
        );
        assert_round_trips(&config, &input);
        // Restored, the live cursor is on the leading spacer with its wrap pending.
        let restored = [&input[..], b"\x1b8"].concat();
        let cursor = fed(&config, &restored).cursor;
        assert_eq!((cursor.row, cursor.col, cursor.pending_wrap), (0, 9, true));
        assert_round_trips(&config, &restored);
    }
}

#[test]
fn a_pending_wrap_a_scroll_puts_on_a_leading_spacer_is_not_compared() {
    // `SU` keeps the pending wrap of `xyz` while its cell becomes the leading spacer of `ab中`: only `ESC 8` restores
    // a wrap pending there, and no save holds this one (`docs/engineering/jetty-vt.md` § The state writer).
    let config = Config::new(Size::new(3, 3));
    let input = "\x1b[2;1Hab\u{4e2d}\x1b[1;1Hxyz\x1b[S".as_bytes();
    let source = terminal(&config, input);
    assert!(
        source.cursor().pending_wrap,
        "the fixture's wrap is pending"
    );
    assert_eq!(
        source.grid().rows()[0].cells()[2].kind(),
        crate::grid::CellKind::LeadingSpacer,
        "on a leading spacer"
    );
    assert_round_trips(&config, input);
    // A save elsewhere does not hold it either.
    assert_round_trips(&config, &[b"\x1b[3;1H\x1b7".as_slice(), input].concat());
    // The mask is the leading spacer's only: a pending wrap on an ordinary last cell still differs.
    let (pending, placed) = (fed(&config, b"xyz"), fed(&config, b"xyz\x1b[1;3H"));
    assert!(pending.cursor.pending_wrap);
    assert_ne!(pending.cursor, placed.cursor);
}

/// Feeds `input` to a terminal built from `config`, for a test that goes on to change it.
fn terminal(config: &Config, input: &[u8]) -> crate::Terminal {
    let mut source = crate::Terminal::new(config.clone());
    source.feed(input, std::time::Instant::now(), &mut crate::event::Discard);
    source
}

/// Twelve numbered lines: on `small()` they fill the screen and its 6 rows of scrollback, and scroll 2 rows away.
fn twelve_lines() -> Vec<u8> {
    (1..=12)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\r\n")
        .into_bytes()
}

/// Whether the alternate screen's three modes (`?47`, `?1047`, `?1049`) are set in `observed`.
fn alternate_bits(observed: &super::observe::Observed) -> [bool; 3] {
    use crate::DecMode;
    [
        DecMode::AltScreen47,
        DecMode::AltScreen1047,
        DecMode::AltScreen1049,
    ]
    .map(|mode| observed.modes.dec(mode))
}

#[test]
fn the_alternate_screen_over_a_full_primary_round_trips() {
    use crate::grid::ScreenKind;
    let config = small();
    // The switch must not push the primary's rows into history, nor clear them.
    let mut input = twelve_lines();
    input.extend_from_slice(b"\x1b[31m\x1b[?1049h\x1b[2;3Halt\x1b7\x1b[4;1H\x1b[44mx");
    let source = fed(&config, &input);
    assert_eq!(source.active, ScreenKind::Alternate);
    assert_eq!(
        source.primary.history.len(),
        6,
        "the fixture's history is full"
    );
    assert!(source.primary.saved.is_some() && source.alternate.saved.is_some());
    assert_round_trips(&config, &input);
}

#[test]
fn each_alternate_switch_mode_round_trips() {
    use crate::grid::ScreenKind;
    let config = small();
    for n in [47, 1047, 1049] {
        let entered = format!("ab\r\ncd\x1b[?{n}hxy\x1b[1;5Hz");
        let observed = fed(&config, entered.as_bytes());
        assert_eq!(observed.active, ScreenKind::Alternate, "?{n}h");
        assert_eq!(alternate_bits(&observed), [true; 3], "?{n}h");
        assert_round_trips(&config, entered.as_bytes());
        // Left again: ?47 and ?1049 leave the alternate screen's text; ?1047 clears it first.
        let left = format!("{entered}\x1b[?{n}l");
        let observed = fed(&config, left.as_bytes());
        assert_eq!(observed.active, ScreenKind::Primary, "?{n}l");
        assert_eq!(alternate_bits(&observed), [false; 3], "?{n}l");
        assert_round_trips(&config, left.as_bytes());
        // Entered by one mode and left by another.
        for m in [47, 1047, 1049] {
            assert_round_trips(&config, format!("{entered}\x1b[?{m}l").as_bytes());
        }
    }
}

#[test]
fn kitty_stacks_per_screen_round_trip() {
    let config = small();
    let input = b"\x1b[>1u\x1b[?1049h\x1b[>5u\x1b[>3u";
    let observed = fed(&config, input);
    assert_eq!(
        (
            observed.primary.kitty.current.bits(),
            observed.alternate.kitty.current.bits(),
        ),
        (1, 3),
        "the fixture pushes a set on each screen"
    );
    assert_round_trips(&config, input);
    // The alternate screen's stack is kept while the primary is active.
    assert_round_trips(&config, &[&input[..], b"\x1b[?1049l"].concat());
}

#[test]
fn leaving_the_alternate_screen_after_a_round_trip_restores_the_primary() {
    use super::observe::{assert_observe_the_same, assert_terminal_round_trips};
    let config = small();
    let mut input = twelve_lines();
    input.extend_from_slice(b"\x1b[3;4H\x1b[1;32m\x1b[?1049h\x1b[2;2H\x1b[mon the alternate");
    let mut source = terminal(&config, &input);
    let mut target = assert_terminal_round_trips(&source, &input);
    let leave = b"\x1b[?1049l";
    for t in [&mut source, &mut target] {
        t.feed(leave, std::time::Instant::now(), &mut crate::event::Discard);
    }
    input.extend_from_slice(leave);
    let restored = fed(&config, &input).cursor;
    assert_eq!(
        (restored.row, restored.col),
        (2, 3),
        "the fixture restores the primary's cursor"
    );
    assert_observe_the_same(
        &source,
        &target,
        &input,
        b"(the round trip's bytes, then ?1049l)",
    );
}

#[test]
fn an_inactive_alternate_screen_round_trips() {
    use crate::grid::ScreenKind;
    let config = small();
    // ?47 and ?1049 leave the alternate screen's text behind; the primary is active over it.
    let input = b"primary\x1b[?47h\x1b[3;1Halternate\x1b[?47l";
    let observed = fed(&config, input);
    assert_eq!(observed.active, ScreenKind::Primary);
    assert_ne!(
        observed.alternate.rows, observed.primary.rows,
        "the fixture's alternate screen holds text"
    );
    assert_round_trips(&config, input);
    let mut input = twelve_lines();
    input.extend_from_slice(b"\x1b[?1049h\x1b[44m\x1b[2J\x1b[1;1Hfull screen\x1b[?1049l");
    assert_round_trips(&config, &input);
    // The alternate screen's own saved cursor and kitty stack, its rows wrapping, wide and marked.
    assert_round_trips(
        &config,
        "\x1b[?47habcdefghi中\x1b]133;A\x1b\\x\x1b[2;2H\x1b7\x1b[>2u\x1b[?47l".as_bytes(),
    );
}

#[test]
fn the_alternate_screens_cursor_round_trips() {
    let config = small();
    // A pending wrap on the alternate screen, margins and origin mode taken there, and the charsets.
    assert_round_trips(&config, b"\x1b[?1049h0123456789");
    assert_round_trips(&config, b"\x1b[?1049h\x1b[2;3r\x1b[?6h\x1b[2;4Hx\x1b)0\x0e");
    assert_round_trips(&config, b"\x1b[2;3r\x1b[?1049h\x1b[3g\x1b[5G\x1bH");
}

#[test]
fn the_alternate_screen_after_a_resize_round_trips() {
    use super::observe::assert_terminal_round_trips;
    let mut input = twelve_lines();
    input.extend_from_slice(b"\x1b7\x1b[?1049habcdefgh\x1b7");
    for leave in [&b""[..], b"\x1b[?47l"] {
        let input = [&input[..], leave].concat();
        let mut source = terminal(&small(), &input);
        source.resize(Size::new(7, 3));
        assert_terminal_round_trips(&source, &input);
    }
}

/// Every reachable combination of the alternate-screen modes and saved cursors. Only a switch writes the bits of
/// `?47`, `?1047` and `?1049` (`report_active_screen`, which `?1048` also calls), always all three to whether the
/// alternate screen is active; RIS clears them with the primary active. So a state is the active screen, `?1048`,
/// and whether each screen has a saved cursor. `?1048` set with neither saved is unreachable: setting it saves on the
/// active screen, and only RIS empties a slot, clearing it.
#[test]
fn every_alternate_screen_combination_round_trips() {
    use crate::DecMode;
    use crate::grid::ScreenKind;
    let config = small();
    for alternate_active in [false, true] {
        for with_1048 in [false, true] {
            for primary_saved in [false, true] {
                for alternate_saved in [false, true] {
                    if with_1048 && !primary_saved && !alternate_saved {
                        continue;
                    }
                    let save: &[u8] = if with_1048 { b"\x1b[?1048h" } else { b"\x1b7" };
                    let mut input = b"p\x1b[1;3H".to_vec();
                    if primary_saved {
                        input.extend_from_slice(save);
                    }
                    input.extend_from_slice(b"\x1b[?47ha\x1b[2;4H");
                    if alternate_saved {
                        input.extend_from_slice(save);
                    }
                    if !alternate_active {
                        input.extend_from_slice(b"\x1b[?47l");
                    }
                    input.extend_from_slice(b"\x1b[3;5H");
                    let observed = fed(&config, &input);
                    let active = if alternate_active {
                        ScreenKind::Alternate
                    } else {
                        ScreenKind::Primary
                    };
                    let shape = (
                        observed.active,
                        alternate_bits(&observed),
                        observed.modes.dec(DecMode::SaveCursor1048),
                        observed.primary.saved.is_some(),
                        observed.alternate.saved.is_some(),
                    );
                    assert_eq!(
                        shape,
                        (
                            active,
                            [alternate_active; 3],
                            with_1048,
                            primary_saved,
                            alternate_saved
                        ),
                        "the fixture {}",
                        input.escape_ascii()
                    );
                    assert_round_trips(&config, &input);
                }
            }
        }
    }
    // ?1048 reset after a save on either screen: the save stays, the mode does not.
    assert_round_trips(
        &config,
        b"\x1b[?1048h\x1b[?1048l\x1b[?47h\x1b[?1048h\x1b[?1048l",
    );
    // Set on the alternate screen alone, the primary's slot empty.
    assert_round_trips(&config, b"\x1b[?47h\x1b[?1048h\x1b[?47l");
    // A soft reset on the alternate screen saves its default cursor there.
    assert_round_trips(&config, b"\x1b[?1049h\x1b[!p\x1b[?1049l");
}

/// Feeds `head` to a terminal, round trips it into a fresh one, then feeds `rest` to both and asserts they observe the
/// same: the sequence `head` leaves unfinished finishes in the target as in the source.
#[track_caller]
fn assert_finishes_the_same(config: &Config, head: &[u8], rest: &[u8]) {
    use super::observe::{assert_observe_the_same, assert_terminal_round_trips};
    let mut source = terminal(config, head);
    let written = [&source.state_as_vt()[..], rest].concat();
    let mut target = assert_terminal_round_trips(&source, head);
    for t in [&mut source, &mut target] {
        t.feed(rest, std::time::Instant::now(), &mut crate::event::Discard);
    }
    assert_observe_the_same(&source, &target, &[head, rest].concat(), &written);
}

#[test]
fn an_unfinished_sequence_finishes_the_same() {
    let config = small();
    let cases: [(&[u8], &[u8]); 9] = [
        (b"\x1b[", b"31mX"),
        (b"\x1b[1;", b"4H"),
        (b"\x1b[?", b"25l"),
        (b"\x1b[>4;", b"2m"),
        (b"\x1b(", b"0q"),
        (b"\x1b]2;par", b"tial\x07"),
        (b"\x1bP=1s", b"\x1b\\"),
        (b"\xe4\xb8", b"\xad"),
        (b"\x1b[38:2::1:2", b":3mX"),
    ];
    for (head, rest) in cases {
        assert_finishes_the_same(&config, head, rest);
    }
}

/// Every state the parser can rest in, the ignore and string states included.
#[test]
fn every_parser_state_finishes_the_same() {
    let config = small();
    // The 32 parameters the parser keeps.
    let full = "1;".repeat(32);
    let cases: Vec<(Vec<u8>, &[u8])> = vec![
        // Ground: nothing pending, a cut character after text and a pen, one begun after an abandoned ESC.
        (b"abc".to_vec(), b"def"),
        (b"\x1b[31mab\xf0\x9f".to_vec(), b"\x98\x80X"),
        (b"\xc3".to_vec(), b"\xa9"),
        (b"\xe4".to_vec(), b"AB"),
        (b"\x1b\xe4\xb8".to_vec(), b"\xadX"),
        // Escape, and its intermediates: one, two, and a third that makes the final dispatch nothing.
        (b"\x1b".to_vec(), b"7"),
        (b"\x1b(((".to_vec(), b"0q"),
        (b"\x1b#".to_vec(), b"8"),
        // A CSI header: entry, parameters (dropped past the cap, saturated), intermediates, ignored.
        (b"ab\x1b[".to_vec(), b"2D!"),
        (format!("\x1b[{full}4").into_bytes(), b"mX"),
        (format!("\x1b[{full}").into_bytes(), b"mX"),
        (b"\x1b[2;99999".to_vec(), b"HX"),
        (b"\x1b[2 ".to_vec(), b"qX"),
        (b"\x1b[2   ".to_vec(), b"qX"),
        (b"\x1b[!".to_vec(), b"pX"),
        (b"\x1b[1?".to_vec(), b"5mX"),
        // A DCS header: entry, parameters, intermediates; hooked, its data, an ESC in it; ignored.
        (b"\x1bP".to_vec(), b"=1s\x1b\\"),
        (b"\x1bP=".to_vec(), b"1s\x1b\\"),
        (b"\x1bP=1 ".to_vec(), b"s\x1b\\X"),
        (b"\x1bP=1   ".to_vec(), b"s\x1b\\X"),
        (b"\x1bP=1sdata".to_vec(), b"more\x1b\\X"),
        (b"\x1b[?2026h\x1bP=2s".to_vec(), b"\x1b\\X"),
        (b"\x1bPq#0".to_vec(), b"data\x1b\\X"),
        (b"\x1bP=1sdata\x1b".to_vec(), b"\\X"),
        (b"\x1bP=1s\x1b".to_vec(), b"[31mX"),
        (b"\x1bP=1?".to_vec(), b"s\x1b\\X"),
        // OSC: being read, an ESC in it, and cut at the cap (only a title survives the cut).
        (b"\x1b]2;title\x1b".to_vec(), b"\\X"),
        (b"\x1b]2;title\x1b".to_vec(), b"[31mX"),
        (b"\x1b]7;file://host/".to_vec(), b"tmp\x1b\\"),
        // SOS, PM and APC.
        (b"\x1bX".to_vec(), b"a\x1b\\X"),
        (b"\x1b^ab".to_vec(), b"c\x1b\\X"),
        (b"\x1b_abc".to_vec(), b"def\x07ghi\x1b\\X"),
    ];
    for (head, rest) in cases {
        assert_finishes_the_same(&config, &head, rest);
    }
}

#[test]
fn an_osc_cut_at_the_cap_finishes_the_same() {
    // Its kept bytes are written, and one more, so the target's is cut too: a cut shell mark is dropped (whole, it
    // marks the row), a cut title kept.
    let config = small();
    for head in [&b"\x1b]133;A;k="[..], b"\x1b]2;"] {
        let mut head = head.to_vec();
        head.resize(2 + crate::parser::MAX_OSC_BYTES + 10, b'a');
        assert_finishes_the_same(&config, &head, b"\x1b\\X");
    }
}

#[test]
fn a_history_over_its_cap_round_trips_as_its_newest_cap_rows() {
    // Six 10-column lines in a full six-row history, then narrowed to 5 columns: the reflow keeps all twelve rows it
    // made (`History::REFLOW_CAP_MULTIPLE`), twice the cap.
    let mut source = crate::Terminal::new(small());
    let now = std::time::Instant::now();
    let lines: Vec<String> = (0..10)
        .map(|n| format!("{n}{n}{n}{n}{n}{n}{n}{n}{n}{n}"))
        .collect();
    source.feed(
        lines.join("\r\n").as_bytes(),
        now,
        &mut crate::event::Discard,
    );
    source.resize(Size::new(5, 4));
    let held = source.grid().history().len();
    assert!(held > 6, "the reflow kept {held} rows, not over the cap");

    let written = source.state_as_vt();
    let (_, _, state) = source.observe_parts();
    let mut target = crate::Terminal::new(state.config.clone());
    target.feed(&written, now, &mut crate::event::Discard);

    // The target's history is held to its cap as it reads the rows: the oldest `held - 6` are lost, the rest match.
    let (want, got) = (
        super::observe::observe(&source),
        super::observe::observe(&target),
    );
    assert_eq!(got.primary.history.len(), 6, "the target holds its cap");
    assert_eq!(got.primary.history[..], want.primary.history[held - 6..]);
    assert_eq!(got.primary.rows, want.primary.rows, "the screen is whole");
}
