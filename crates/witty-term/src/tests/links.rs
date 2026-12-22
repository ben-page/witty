//! Link lookup (OSC 8 first, then the detector) and the OSC 7 host.

use crate::ports::EmulatorSettings;
use witty_core::{DetectedKind, RawLink};
use witty_protocol::Pos;
use witty_vt::LineText;

use super::{feed, term};
use crate::TermState;

/// The position of a live row and column.
fn pos(t: &TermState, row: i32, col: u16) -> Pos {
    t.position_at_line(row, col).unwrap()
}

#[test]
fn osc8_beats_detection() {
    let mut t = term();
    feed(
        &mut t,
        "\x1b]8;;https://x.test/\x1b\\src/a.rs:3\x1b]8;;\x1b\\",
    );
    let hit = t
        .link_at(pos(&t, 0, 2), &mut LineText::default())
        .unwrap()
        .unwrap();
    assert_eq!(hit.raw, RawLink::Uri("https://x.test/".into()));
}

#[test]
fn detected_path_maps_to_its_cells() {
    let mut t = term();
    feed(&mut t, "see src/a.rs:3 ok");
    let hit = t
        .link_at(pos(&t, 0, 6), &mut LineText::default())
        .unwrap()
        .unwrap();
    assert_eq!(
        hit.raw,
        RawLink::Text(DetectedKind::Path {
            path: "src/a.rs".into(),
            line: Some(3),
            col: None
        })
    );
    assert_eq!(hit.ranges.len(), 1);
    assert_eq!(
        (hit.ranges[0].start, hit.ranges[0].end),
        (pos(&t, 0, 4), pos(&t, 0, 13))
    );
    assert_eq!(
        t.link_at(pos(&t, 0, 0), &mut LineText::default()).unwrap(),
        None
    );
}

#[test]
fn detected_url_after_a_wide_character_and_across_a_wrap() {
    let mut t = term();
    // Twenty columns: the URL starts at column 3 (after a two-column character and a space) and wraps.
    feed(&mut t, "\u{4e2d} https://example.com/abc");
    let hit = t
        .link_at(pos(&t, 1, 2), &mut LineText::default())
        .unwrap()
        .unwrap();
    assert_eq!(
        hit.raw,
        RawLink::Text(DetectedKind::Url("https://example.com/abc".into()))
    );
    assert_eq!(
        (hit.ranges[0].start, hit.ranges[0].end),
        (pos(&t, 0, 3), pos(&t, 1, 5))
    );
}

#[test]
fn cwd_keeps_the_host() {
    let mut t = term();
    feed(&mut t, "\x1b]7;file://box/a\x07\x1b]133;A\x07");
    assert_eq!(
        t.cwd_at(pos(&t, 0, 0)).unwrap(),
        Some(("box".into(), "/a".into()))
    );
    let mut t = term();
    feed(&mut t, "\x1b]7;file:///a\x07\x1b]133;A\x07");
    assert_eq!(
        t.cwd_at(pos(&t, 0, 0)).unwrap(),
        Some((String::new(), "/a".into()))
    );
}

#[test]
fn a_detected_link_ending_in_a_wide_character_ends_on_its_spacer_column() {
    let mut t = term();
    feed(&mut t, "https://a.example/\u{65e5}");
    let hit = t
        .link_at(pos(&t, 0, 2), &mut LineText::default())
        .unwrap()
        .unwrap();
    assert_eq!(
        hit.raw,
        RawLink::Text(DetectedKind::Url("https://a.example/\u{65e5}".into()))
    );
    assert_eq!(
        (hit.ranges[0].start, hit.ranges[0].end),
        (pos(&t, 0, 0), pos(&t, 0, 19))
    );
}

#[test]
fn an_osc8_link_ending_in_a_wide_character_ends_on_its_spacer_column() {
    let mut t = term();
    feed(
        &mut t,
        "\x1b]8;;https://x.test/\x1b\\ab\u{65e5}\x1b]8;;\x1b\\",
    );
    let hit = t
        .link_at(pos(&t, 0, 0), &mut LineText::default())
        .unwrap()
        .unwrap();
    assert_eq!(
        (hit.ranges[0].start, hit.ranges[0].end),
        (pos(&t, 0, 0), pos(&t, 0, 3))
    );
}

/// The live row of absolute line `line` after `lines` lines were fed into a five-row terminal and the cursor sits
/// on the next one.
fn live_row(line: i32, lines: i32) -> i32 {
    line - (lines + 1 - 5)
}

#[test]
fn a_url_longer_than_the_detection_window_is_not_a_link() {
    // Twenty columns: the 800-byte URL takes 40 rows, more than the 16 the detector reads.
    let url = format!("https://example.com/{}", "a".repeat(780));
    let mut t = term();
    feed(&mut t, &format!("{url}\r\n"));
    let mut scratch = LineText::default();
    // Near its start the window's end cuts it; near its end the window's start does.
    assert_eq!(
        t.link_at(pos(&t, live_row(0, 40), 2), &mut scratch)
            .unwrap(),
        None
    );
    assert_eq!(
        t.link_at(pos(&t, live_row(1, 40), 2), &mut scratch)
            .unwrap(),
        None
    );
    assert_eq!(
        t.link_at(pos(&t, live_row(39, 40), 5), &mut scratch)
            .unwrap(),
        None
    );
}

#[test]
fn a_short_url_inside_a_long_cut_line_still_links() {
    let pad = "word ".repeat(100);
    let mut t = term();
    // 500 bytes, the URL (20 bytes, one row), 500 bytes: 51 rows, cut at both ends around the URL.
    feed(&mut t, &format!("{pad}https://a.test/xyz {pad}\r\n"));
    let hit = t
        .link_at(pos(&t, live_row(25, 51), 3), &mut LineText::default())
        .unwrap()
        .unwrap();
    assert_eq!(
        hit.raw,
        RawLink::Text(DetectedKind::Url("https://a.test/xyz".into()))
    );
}

#[test]
fn a_url_cut_by_the_window_just_after_punctuation_is_not_a_link() {
    // The 16-row window ends on byte 319, the `.`: trimming it must not hide that the URL runs on past the window.
    let url = format!(
        "https://example.com/{}.{}",
        "a".repeat(299),
        "b".repeat(480)
    );
    let mut t = term();
    feed(&mut t, &format!("{url}\r\n"));
    assert_eq!(
        t.link_at(pos(&t, live_row(0, 40), 2), &mut LineText::default())
            .unwrap(),
        None
    );
}

#[test]
fn a_path_whose_start_was_evicted_is_not_a_link() {
    // Two rows of history: the path's first three rows are evicted, so what is left reads as a relative path.
    let mut t = TermState::new(20, 5, 2);
    feed(&mut t, &format!("/{}end.rs", "abcdefghi/".repeat(19)));
    assert_eq!(
        t.link_at(pos(&t, 0, 4), &mut LineText::default()).unwrap(),
        None
    );
}

#[test]
fn a_link_never_extends_past_the_last_column() {
    // Twenty columns: the URL fills row 0 exactly, so the next character starts past the last column.
    let url = "https://example.com/";
    assert_eq!(url.len(), 20);

    // Autowrap off: the wide character has no room, is dropped, and the link ends in the last column.
    let mut t = term();
    feed(&mut t, &format!("\x1b[?7l{url}\u{65e5}"));
    let hit = t
        .link_at(pos(&t, 0, 2), &mut LineText::default())
        .unwrap()
        .unwrap();
    assert_eq!(hit.raw, RawLink::Text(DetectedKind::Url(url.into())));
    assert_eq!(
        (hit.ranges[0].start, hit.ranges[0].end),
        (pos(&t, 0, 0), pos(&t, 0, 19))
    );

    // Autowrap on: the wide character wraps to row 1 and the link ends on its spacer.
    let mut t = term();
    feed(&mut t, &format!("{url}\u{65e5}"));
    let hit = t
        .link_at(pos(&t, 0, 2), &mut LineText::default())
        .unwrap()
        .unwrap();
    assert_eq!(
        hit.raw,
        RawLink::Text(DetectedKind::Url(format!("{url}\u{65e5}")))
    );
    let last = hit.ranges.last().unwrap();
    assert_eq!(last.end, pos(&t, 1, 1));
}

#[test]
fn a_handed_over_screen_keeps_what_was_printed_elsewhere() {
    let mut t = term();
    t.set_elsewhere(true);
    feed(&mut t, "/etc/hosts");
    t.set_elsewhere(false);
    let restored = TermState::from_vt(
        20,
        5,
        EmulatorSettings {
            scrollback: 1000,
            kitty_keyboard: false,
            ..EmulatorSettings::default()
        },
        &t.state_as_vt(),
        std::time::Instant::now(),
    );
    for screen in [&t, &restored] {
        assert_eq!(screen.elsewhere_at(pos(screen, 0, 1)), Ok(true));
        assert_eq!(screen.elsewhere_at(pos(screen, 1, 1)), Ok(false));
    }
}

#[test]
fn link_origins_refuse_missing_or_unordered_positions() {
    use witty_protocol::PosRange;
    let mut t = term();
    feed(&mut t, "one\r\ntwo");
    let a = pos(&t, 0, 1);
    let b = pos(&t, 1, 1);
    let one = PosRange::new(a, a);
    let two = PosRange::new(b, b);
    for mut runs in [vec![], vec![two], vec![two, one], vec![PosRange::new(b, a)]] {
        assert!(t.link_origins(a, &mut runs).is_err(), "{runs:?}");
    }
    feed(&mut t, "\x1bc");
    assert!(t.link_origins(a, &mut vec![one]).is_err());
}

#[test]
fn a_file_run_clipped_by_the_viewport_cannot_borrow_a_local_target() {
    let mut t = TermState::new(10, 3, 20);
    let open = "\x1b]8;id=x;file:///etc/hosts\x07";
    let close = "\x1b]8;;\x07";
    feed(
        &mut t,
        &format!(
            "\x1b]7;file://remote/tmp\x07\x1b]133;C\x07{open}abcdefghijk\x1b]7;file:///tmp\x07\x1b]133;C\x07lm{close}\r\n{open}local{close}\r\n"
        ),
    );
    let at = pos(&t, 1, 0);
    let mut ranges = t
        .link_at(at, &mut LineText::default())
        .unwrap()
        .unwrap()
        .ranges;
    assert_eq!(ranges.len(), 2);
    let origins = t.link_origins(at, &mut ranges).unwrap();
    assert_eq!(origins.elsewhere(""), [true, false]);
}

#[test]
fn file_runs_use_the_same_mark_reach_as_a_direct_lookup() {
    let mut t = TermState::new(10, 3, 11_000);
    let run = "\x1b]8;id=x;file:///tmp/file\x07x\x1b]8;;\x07";
    feed(
        &mut t,
        &format!(
            "\x1b]7;file://box/a\x07\x1b]133;C\x07{}{run} {run}\r\n{run}",
            "\r\n".repeat(9_999)
        ),
    );
    let at = pos(&t, 2, 0);
    let mut ranges = t
        .link_at(at, &mut LineText::default())
        .unwrap()
        .unwrap()
        .ranges;
    let origins = t.link_origins(at, &mut ranges).unwrap();
    assert_eq!(origins.cwd(), t.cwd_at(at).unwrap());
    assert_eq!(origins.elsewhere(""), [true, true, false]);
    assert_eq!(
        t.link_origins(at, &mut ranges).unwrap().elsewhere("BOX"),
        [false; 3]
    );
}

#[test]
fn an_offscreen_file_query_keeps_just_the_pointer_run() {
    let mut t = term();
    let run = "\x1b]8;id=x;file:///tmp/file\x07x\x1b]8;;\x07";
    feed(&mut t, run);
    let at = pos(&t, 0, 0);
    feed(&mut t, &format!("{}{run}", "\r\n".repeat(100)));
    let mut ranges = t
        .link_at(at, &mut LineText::default())
        .unwrap()
        .unwrap()
        .ranges;
    assert_eq!(ranges.len(), 2);
    t.link_origins(at, &mut ranges).unwrap();
    assert_eq!(ranges, [witty_protocol::PosRange::new(at, at)]);
}

#[test]
fn a_wrapped_sandbox_path_keeps_all_its_cells_and_rejects_a_cut_token() {
    let mut t = term();
    feed(&mut t, "sandbox:/tmp/path.rs:12");
    let mut scratch = LineText::default();
    for at in [pos(&t, 0, 2), pos(&t, 1, 1)] {
        let hit = t.link_at(at, &mut scratch).unwrap().unwrap();
        assert_eq!(
            hit.raw,
            RawLink::Text(DetectedKind::Path {
                path: "/tmp/path.rs".into(),
                line: Some(12),
                col: None,
            })
        );
        assert_eq!(
            (hit.ranges[0].start, hit.ranges[0].end),
            (pos(&t, 0, 0), pos(&t, 1, 2))
        );
    }
    // Twenty columns and forty rows. The first cut falls just after a dot.
    let mut t = term();
    let long = format!("sandbox:/{}.{}", "a".repeat(310), "b".repeat(480));
    feed(&mut t, &format!("{long}\r\n"));
    for line in [0, 39] {
        assert_eq!(
            t.link_at(pos(&t, live_row(line, 40), 2), &mut scratch)
                .unwrap(),
            None
        );
    }
}
