//! A row remembers text printed elsewhere until the whole row is erased.
use super::common::{feed, run};
use crate::shared::terminal_with_scrollback;
use jetty_vt::{Event, Point, QueryError, Row, Terminal};

fn flags(t: &Terminal) -> Vec<bool> {
    t.grid()
        .history()
        .iter()
        .chain(t.grid().rows())
        .map(Row::is_elsewhere)
        .collect()
}

#[test]
fn text_printed_while_on_flags_its_rows() {
    let mut t = run(10, 4, b"a\r\n");
    t.set_elsewhere(true);
    feed(&mut t, b"b\r\nc");
    t.set_elsewhere(false);
    feed(&mut t, b"\r\nd");
    assert_eq!(flags(&t), [false, true, true, false]);
}

#[test]
fn every_way_to_print_flags() {
    for (before, input, count) in [
        ("", "abcdefghijklmn", 3),
        ("", "abcde中", 2),
        ("abcde", "中", 1),
        ("", "\x1b[4hx", 1),
        ("", "\x1b(0q", 1),
        ("x", "\x1b[b", 1),
        ("", "é", 1),
        ("x", "\u{301}", 1),
        ("", "\x1b[2C\x1b[31m\r\n", 0),
    ] {
        let mut t = run(6, 4, before.as_bytes());
        t.set_elsewhere(true);
        feed(&mut t, input.as_bytes());
        let start = usize::from(before == "abcde");
        let mut expected = [false; 4];
        expected[start..start + count].fill(true);
        assert_eq!(flags(&t), expected, "{input:?}");
    }
}

#[test]
fn only_erasing_the_whole_row_clears_it() {
    for erase in ["\r\x1b[K", "\x1b[2K", "\x1b[H\x1b[J", "\r\x1b[10X"] {
        let mut t = run(10, 4, b"");
        t.set_elsewhere(true);
        feed(&mut t, b"remote");
        t.set_elsewhere(false);
        for edit in ["\rx", "\r\x1b[3C\x1b[K", "\x1b[1;1H\x1b[2X"] {
            feed(&mut t, edit.as_bytes());
            assert!(flags(&t)[0], "{edit:?}");
        }
        feed(&mut t, erase.as_bytes());
        assert!(!flags(&t)[0], "{erase:?}");
        feed(&mut t, b"local");
        assert!(!flags(&t)[0]);
    }
}

#[test]
fn the_flag_moves_with_its_row() {
    let mut t = run(10, 4, b"a\r\n");
    t.set_elsewhere(true);
    feed(&mut t, b"b");
    t.set_elsewhere(false);
    feed(&mut t, b"\r\nc\x1b[H\x1b[L");
    assert_eq!(flags(&t), [false, false, true, false]);
    feed(&mut t, b"\x1b[M");
    // DL at the top takes the deleted row into history.
    assert_eq!(flags(&t), [false, false, true, false, false]);
    let mut region = run(10, 4, b"a\r\nb\r\n");
    region.set_elsewhere(true);
    feed(&mut region, b"c\x1b[2;4r\x1b[S");
    assert_eq!(flags(&region), [false, true, false, false]);
    feed(&mut t, b"\x1b[S");
    assert_eq!(flags(&t), [false, false, true, false, false, false]);
    feed(&mut t, b"\x1b[2J");
    assert!(t.grid().history().iter().any(Row::is_elsewhere));
    assert!(!t.grid().rows().iter().any(Row::is_elsewhere));

    let mut t = terminal_with_scrollback(10, 2, 3);
    t.set_elsewhere(true);
    feed(&mut t, b"a\r\nb\r\nc\r\nd\r\ne\r\nf");
    t.set_elsewhere(false);
    feed(&mut t, b"\r\ng");
    assert_eq!(flags(&t), [true, true, true, true, false]);
}

#[test]
fn a_reset_keeps_the_hosts_answer() {
    let mut t = run(10, 4, b"");
    t.set_elsewhere(true);
    feed(&mut t, b"x\x1bc");
    assert_eq!(flags(&t), [false; 4]);
    feed(&mut t, b"y");
    assert_eq!(flags(&t), [true, false, false, false]);
}

#[test]
fn the_handoff_sequence_flags_one_row_and_nothing_else() {
    // These literal bytes are part of the cross-version handoff format.
    let mut t = run(10, 2, b"\x1b]7;file:///work\x07ab");
    let events = feed(&mut t, b"\x1b]633;P;JettyElsewhere=1\x1b\\");
    assert!(matches!(events.as_slice(), [Event::ShellMark(_)]));
    let row = &t.grid().rows()[0];
    assert!(row.marks().is_empty());
    assert!(row.cwd().is_none());
    assert_eq!(flags(&t), [true, false]);
    feed(&mut t, b"\x1b]633;P;JettyElsewhere=0\x07\r\nnext");
    assert_eq!(flags(&t), [true, false]);
    for payload in [
        "633;P;JettyElsewhere=0",
        "633;P;JettyElsewhere=",
        "633;P;JettyElsewhere=11",
        "633;P;jettyelsewhere=1",
        "133;P;JettyElsewhere=1",
        "633;P;x;JettyElsewhere=1",
    ] {
        let t = run(10, 2, format!("\x1b]{payload}\x07").as_bytes());
        assert_eq!(flags(&t), [false, false], "{payload}");
    }
}

#[test]
fn elsewhere_at_answers_for_the_row() {
    let mut t = terminal_with_scrollback(4, 2, 2);
    feed(&mut t, b"abcd");
    t.set_elsewhere(true);
    feed(&mut t, b"e");
    let first = t.position_at(Point { row: 0, col: 0 }).unwrap();
    let second = t.position_at(Point { row: 1, col: 0 }).unwrap();
    assert_eq!(t.elsewhere_at(first), Ok(false));
    assert_eq!(t.elsewhere_at(second), Ok(true));
    feed(&mut t, b"\r\n\r\n");
    assert_eq!(t.elsewhere_at(second), Ok(true));
    feed(&mut t, b"\x1b[?47h");
    assert_eq!(t.elsewhere_at(second), Err(QueryError::OtherScreen));
    feed(&mut t, b"\x1b[?47l\r\n\r\n");
    assert_eq!(t.elsewhere_at(second), Err(QueryError::Stale));
}

#[test]
fn a_taller_reflow_retains_trailing_flags_after_pulling_history() {
    for (prefix, height, expected, flagged) in [
        ("", 3, vec!["abc", "def", ""], true),
        ("h\r\n", 3, vec!["h", "abc", "def"], false),
        ("h\r\n", 4, vec!["h", "abc", "def", ""], true),
    ] {
        let input = format!("{prefix}abcdef\r\n\x1b]633;P;JettyElsewhere=1\x07\x1b[H");
        let mut t = run(6, 2, input.as_bytes());
        t.resize(jetty_vt::Size::new(3, height));
        assert_eq!(super::common::rows(&t), expected);
        assert!(t.grid().history().is_empty());
        let mut wanted = vec![false; usize::from(height)];
        wanted[usize::from(height - 1)] = flagged;
        assert_eq!(flags(&t), wanted);
    }
}

#[test]
fn the_alignment_test_prints_on_every_row() {
    let mut t = run(6, 2, b"");
    t.set_elsewhere(true);
    feed(&mut t, b"\x1b#8");
    assert_eq!(flags(&t), [true, true]);
    t.set_elsewhere(false);
    feed(&mut t, b"\x1b#8");
    assert_eq!(flags(&t), [true, true]);
}
