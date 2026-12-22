//! Round trips of tab stops, charsets, saved cursors, the pen, the kitty stack and pending wraps on leading spacers.

use super::*;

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
    use super::super::observe::{assert_terminal_round_trips, observe};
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
    // a wrap pending there, and no save holds this one (`docs/engineering/witty-vt/state-writer.md`).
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

#[test]
fn decst8c_round_trip_carries_only_stops_in_the_current_width() {
    let config = Config::new(Size::new(20, 2));
    let bytes = b"\x1b[3g\x1b[5G\x1bH\x1b[?5W";
    let tabs = fed(&config, bytes).tabs;
    assert_eq!((tabs.stops, tabs.defaults_beyond), (vec![8, 16], false));
    assert_round_trips(&config, bytes);
}

#[test]
fn overrides_reverse_video_and_subscriptions_round_trip() {
    assert_round_trips(&small(), b"\x1b[?5;2031;2048h\x1b]4;12;#ddeeff;231;rgb:f/0/1\x07\x1b]10;#123456;#abcdef;#8899ff\x07\x1b[4:4;58:5:12mX");
}

#[test]
fn grapheme_preference_keeps_legacy_cells_separate_during_replay() {
    let mut config = small();
    config.grapheme_clustering = true;
    for input in ["\x1b[?2027l👍🏽!", "\x1b[?2027l👍🏽!\x1b[?2027h👍🏽!"] {
        assert_text_round_trips(&config, input.as_bytes());
    }
}
