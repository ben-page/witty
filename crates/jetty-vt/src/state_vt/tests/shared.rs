//! Round trips of links, marks, titles and the modes a terminal shares across its screens.

use super::*;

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
