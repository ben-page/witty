//! A history over its cap round trips as its newest cap rows, and the writer writes only those.

use super::*;
use crate::grid::{CellKind, MarkKinds};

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

    // The writer writes the newest 6 history rows, all that the target, held to its cap, keeps: they match.
    let (want, got) = (
        super::super::observe::observe(&source),
        super::super::observe::observe(&target),
    );
    assert_eq!(got.primary.history.len(), 6, "the target holds its cap");
    assert_eq!(got.primary.history[..], want.primary.history[held - 6..]);
    assert_eq!(got.primary.rows, want.primary.rows, "the screen is whole");
    // The oldest `held - 6` are not written, so the target writes the same bytes.
    assert_eq!(
        target.state_as_vt().escape_ascii().to_string(),
        written.escape_ascii().to_string(),
        "the written bytes are a fixed point"
    );
}

/// Feeds `lines`, joined by CRLF, to a terminal built from `small()`, then narrows it to 5 columns. Returns the
/// terminal and its input.
fn narrowed(lines: &[&str]) -> (crate::Terminal, Vec<u8>) {
    let input = lines.join("\r\n").into_bytes();
    let mut source = terminal(&small(), &input);
    source.resize(Size::new(5, 4));
    (source, input)
}

/// Asserts that the bytes `source` writes, fed to a fresh terminal, make it write the same bytes.
#[track_caller]
fn assert_fixed_point(source: &crate::Terminal) {
    let written = source.state_as_vt();
    let (_, _, state) = source.observe_parts();
    let mut target = crate::Terminal::new(state.config.clone());
    target.feed(
        &written,
        std::time::Instant::now(),
        &mut crate::event::Discard,
    );
    assert_eq!(
        target.state_as_vt().escape_ascii().to_string(),
        written.escape_ascii().to_string(),
        "the written bytes are a fixed point"
    );
}

/// The newest `cap` rows round trip, and the written bytes are a fixed point.
#[track_caller]
fn assert_cut_round_trips(source: &crate::Terminal, input: &[u8]) {
    super::super::observe::assert_terminal_round_trips_to_cap(source, input);
    assert_fixed_point(source);
}

/// The history row just before the cut (the newest dropped) and the one after it (the oldest kept).
fn at_the_cut(source: &crate::Terminal) -> (&crate::grid::Row, &crate::grid::Row) {
    let history = source.grid().history();
    let cut = history
        .len()
        .checked_sub(history.cap())
        .expect("the history is at or over its cap");
    let dropped = cut.checked_sub(1).and_then(|newest| history.get(newest));
    let (Some(dropped), Some(kept)) = (dropped, history.get(cut)) else {
        panic!("the history holds rows on both sides of the cut: a reflow kept rows over its cap");
    };
    (dropped, kept)
}

#[test]
fn a_dropped_rows_last_column_tab_start_owes_the_kept_row_nothing() {
    // A reflow clears tab starts, so the row is made after it: `abc`, a tab start, `Z` wrapping into `Y`, then ICH
    // moves the tab start into the last column (pushing `Z` off), as the writer makes one. Eight lines more push the
    // pair to the cut: the newest dropped row ends in a tab start, which the writer makes by a shift from the row it
    // wraps into, the oldest kept.
    let (mut source, mut input) = narrowed(&[
        "0000000000",
        "1111111111",
        "2222222222",
        "3333333333",
        "4444444444",
        "5555555555",
        "6666666666",
        "7777777777",
        "8888888888",
        "9999999999",
    ]);
    let more = format!(
        "\r\nabc\tZY\x1b[A\x1b[4G\x1b[@\x1b[B\r\n{}",
        "n\r\n".repeat(8)
    );
    source.feed(
        more.as_bytes(),
        std::time::Instant::now(),
        &mut crate::event::Discard,
    );
    input.extend_from_slice(more.as_bytes());
    let (dropped, kept) = at_the_cut(&source);
    assert!(dropped.wraps(), "the dropped row wraps into the kept one");
    assert!(
        dropped.cells()[4].is_tab_start(),
        "the dropped row's last column is a tab start"
    );
    assert_eq!(
        kept.cells()[0].ch(),
        'Y',
        "the kept row is the one it wraps into"
    );
    assert_cut_round_trips(&source, &input);
}

#[test]
fn the_rows_at_the_cut_round_trip() {
    const TEN: [&str; 10] = [
        "0000000000",
        "1111111111",
        "2222222222",
        "3333333333",
        "4444444444",
        "5555555555",
        "6666666666",
        "7777777777",
        "8888888888",
        "9999999999",
    ];

    // The oldest kept row continues a line whose first row is dropped: a one-row line among the newest makes the cut
    // fall inside a line.
    let mut lines = TEN;
    lines[7] = "77777";
    let (source, input) = narrowed(&lines);
    let (dropped, kept) = at_the_cut(&source);
    assert!(dropped.wraps(), "the dropped row wraps into the kept one");
    assert_eq!(kept.cells()[0].ch(), '4', "the kept row is line 4's second");
    assert_cut_round_trips(&source, &input);

    // The oldest kept row starts with a wide character after the dropped row's leading spacer: at 5 columns,
    // `abcd中efgh` is `abcd` and a leading spacer, then `中efg`, then `h`.
    let mut lines = TEN;
    lines[5] = "abcd中efgh";
    let (source, input) = narrowed(&lines);
    let (dropped, kept) = at_the_cut(&source);
    assert!(dropped.wraps(), "the dropped row wraps into the kept one");
    assert_eq!(dropped.cells()[4].kind(), CellKind::LeadingSpacer);
    assert_eq!(
        (kept.cells()[0].kind(), kept.cells()[0].ch()),
        (CellKind::Wide, '中')
    );
    assert_cut_round_trips(&source, &input);

    // The only shell mark with another folder is on a dropped row; a kept row has a mark with the terminal's folder.
    let mut lines = TEN.map(String::from);
    lines[0] = format!("\x1b]7;file://host/a\x1b\\\x1b]133;A\x1b\\{}", TEN[0]);
    lines[6] = format!("\x1b]7;file://host/b\x1b\\\x1b]133;A\x1b\\{}", TEN[6]);
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (source, input) = narrowed(&lines);
    let history = source.grid().history();
    let cut = history.len() - history.cap();
    let folders: Vec<(usize, Option<&[u8]>)> = history
        .iter()
        .enumerate()
        .filter(|(_, row)| row.marks().contains(MarkKinds::PROMPT))
        .map(|(i, row)| (i, row.cwd().map(|cwd| &**cwd)))
        .collect();
    assert_eq!(
        folders,
        [
            (0, Some(&b"file://host/a"[..])),
            (cut + 2, Some(&b"file://host/b"[..]))
        ],
        "one mark is dropped, one kept"
    );
    assert_cut_round_trips(&source, &input);

    // A history at exactly its cap, and one under it, lose nothing.
    for (count, held) in [(5, 6), (4, 4)] {
        let (source, input) = narrowed(&TEN[..count]);
        assert_eq!(source.grid().history().len(), held);
        super::super::observe::assert_terminal_round_trips(&source, &input);
        assert_fixed_point(&source);
    }
}
