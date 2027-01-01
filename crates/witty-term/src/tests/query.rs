//! The viewport text accessor.

use super::{feed, term};

#[test]
fn viewport_text_joins_rows_with_newlines() {
    let mut t = term();
    feed(&mut t, "one\r\ntwo  \r\nthree");
    assert_eq!(t.viewport_text(), "one\ntwo\nthree\n\n");
}

#[test]
fn viewport_text_of_an_empty_screen_is_only_row_breaks() {
    assert_eq!(term().viewport_text(), "\n\n\n\n");
}

#[test]
fn viewport_text_keeps_a_wide_character_once() {
    let mut t = term();
    feed(&mut t, "a\u{6f22}b");
    assert_eq!(t.viewport_text().lines().next(), Some("a\u{6f22}b"));
}

#[test]
fn viewport_text_follows_a_scrolled_viewport() {
    let mut t = term();
    for i in 0..30 {
        feed(&mut t, &format!("line {i}\r\n"));
    }
    t.scroll(10);
    let scrolled = t.viewport_text();
    let rows: Vec<&str> = scrolled.split('\n').collect();
    // 30 lines and the empty cursor row: the bottom screen starts at line 26, ten rows up at 16.
    assert_eq!(
        rows,
        ["line 16", "line 17", "line 18", "line 19", "line 20"]
    );
    t.scroll_to_bottom();
    assert_ne!(t.viewport_text(), scrolled);
}

/// Searches `t` for `pattern` from `from` in `direction`, a budget of one row a chunk, resuming on each `More`:
/// the match and how many chunks it took.
fn search_by_row(
    t: &crate::TermState,
    pattern: &str,
    from: witty_protocol::SearchFrom,
    direction: witty_protocol::Direction,
) -> (Option<witty_protocol::PosRange>, usize) {
    let mut query = witty_protocol::SearchQuery::new(
        witty_protocol::WireText::try_new(pattern.to_owned()).expect("within the cap"),
        witty_protocol::Pos::default(),
    );
    query.from = from;
    query.direction = direction;
    let search = crate::Search::new(&query).expect("a valid pattern");
    let (mut from, mut chunks) = (query.from, 0);
    loop {
        chunks += 1;
        match t.search_chunk(&search, from, 1).expect("the edge is held") {
            crate::Chunk::Done(found) => return (found, chunks),
            crate::Chunk::More(next) => from = witty_protocol::SearchFrom::At(next),
        }
    }
}

#[test]
fn search_chunk_from_the_edge_reaches_the_oldest_and_the_newest_cells() {
    use witty_protocol::{Direction, Pos, ScreenView, SearchFrom};
    let mut t = term();
    // Past the 1000 lines of history, so the oldest lines were dropped. Lines alternate `A…` and `B…`; the last two
    // end in a `Y` and a `Z` in their last cell.
    for i in 0..1100 {
        let letter = if i % 2 == 0 { 'A' } else { 'B' };
        feed(&mut t, &format!("{letter}{i}\r\n"));
    }
    feed(
        &mut t,
        &format!("{}Y\r\n{}Z", "-".repeat(19), "-".repeat(19)),
    );
    let oldest = t.oldest();
    let mut starts = Vec::new();
    t.row_starts(&mut starts);
    let [.., before_newest, newest] = starts[..] else {
        panic!("a screen of several rows");
    };
    assert!(t.scroll_to_top(oldest));
    t.row_starts(&mut starts);
    let next = starts[1];
    t.scroll_to_bottom();
    let edge = SearchFrom::Edge(ScreenView::Primary);

    // Forward from the edge: the oldest line's first cell is searched, once. Of `A` and `B`, one starts the oldest
    // line (found in the first chunk); the other starts the next line (found in the second, at its first cell).
    let found_a = search_by_row(&t, "A", edge, Direction::Forward);
    let found_b = search_by_row(&t, "B", edge, Direction::Forward);
    let (first, second) = if found_a.1 == 1 {
        (found_a, found_b)
    } else {
        (found_b, found_a)
    };
    assert_eq!(first, (Some(range(oldest, oldest)), 1));
    assert_eq!(second, (Some(range(next, next)), 2));

    // Backward from the edge: the newest line's last cell is searched, once; the line before it in the next chunk.
    let last_cell = Pos::new(newest.screen, newest.line, 19);
    assert_eq!(
        search_by_row(&t, "Z", edge, Direction::Backward),
        (Some(range(last_cell, last_cell)), 1)
    );
    let line_before = Pos::new(newest.screen, before_newest.line, 19);
    assert_eq!(
        search_by_row(&t, "Y", edge, Direction::Backward),
        (Some(range(line_before, line_before)), 2)
    );
}

fn range(start: witty_protocol::Pos, end: witty_protocol::Pos) -> witty_protocol::PosRange {
    witty_protocol::PosRange::new(start, end)
}
