//! Round trips of the alternate screen and the state each screen holds.

use super::*;

/// Whether the alternate screen's three modes (`?47`, `?1047`, `?1049`) are set in `observed`.
fn alternate_bits(observed: &super::super::observe::Observed) -> [bool; 3] {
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
    use super::super::observe::{assert_observe_the_same, assert_terminal_round_trips};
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
    use super::super::observe::assert_terminal_round_trips;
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

#[test]
fn a_resize_after_a_round_trip_under_the_alternate_lays_out_the_primary_the_same() {
    use super::super::observe::{assert_observe_the_same, observe};
    use crate::grid::ScreenKind;
    let mut config = Config::new(Size::new(10, 6));
    config.scrollback = 6;
    let input = b"aaaaaaaaaa\r\nbbbbbbbb\r\nprompt\x1b[?1049h";
    let mut source = terminal(&config, input);
    let written = source.state_as_vt();
    let mut target = terminal(&config, &written);
    for t in [&mut source, &mut target] {
        t.resize(Size::new(4, 6));
        let now = std::time::Instant::now();
        t.feed(b"\x1b[?1049l", now, &mut crate::event::Discard);
    }
    let text = |row: &crate::grid::ObservedRow<_>| -> String {
        let text: String = row.cells.iter().map(|cell| cell.ch).collect();
        text.trim_end_matches([' ', '\0']).to_owned()
    };
    for t in [&source, &target] {
        let observed = observe(t);
        assert_eq!(observed.active, ScreenKind::Primary);
        let rows: Vec<String> = observed.primary.rows.iter().map(text).collect();
        assert_eq!(rows, ["aaaa", "aa", "bbbb", "bbbb", "prom", "pt"]);
        let history: Vec<String> = observed.primary.history.iter().map(text).collect();
        assert_eq!(history, ["aaaa"]);
        assert_eq!((observed.cursor.row, observed.cursor.col), (5, 2));
    }
    assert_observe_the_same(&source, &target, input, &written);
}

#[test]
fn the_primarys_place_under_the_alternate_round_trips() {
    let config = small();
    // Each primary input with the place its cursor is left in, and whether a wrap is pending there.
    let primaries: [(&str, (u16, u16), bool); 4] = [
        ("0123456789", (0, 9), true),
        ("\x1b[2;3r\x1b[?6h\x1b[2;4Hx", (2, 4), false),
        ("ab\x1b[2;5H\x1b7\x1b[3;2Hcd", (2, 3), false),
        ("0123456789\x1b7", (0, 9), true),
    ];
    for enter in ["\x1b[?47h", "\x1b[?1049h"] {
        for (primary, place, pending_wrap) in primaries {
            let input = format!("{primary}{enter}\x1b[1;1Halt");
            let observed = fed(&config, input.as_bytes());
            assert_eq!(observed.primary_place, Some(place), "{input:?}");
            assert!(!observed.cursor.pending_wrap, "{input:?}");
            let before = fed(&config, primary.as_bytes());
            assert_eq!(before.cursor.pending_wrap, pending_wrap, "{primary:?}");
            assert_round_trips(&config, input.as_bytes());
            // Left again, the primary is active with the alternate's text behind it.
            assert_round_trips(&config, format!("{input}\x1b[?47l").as_bytes());
        }
    }
}
