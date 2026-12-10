//! Tests of `Terminal`'s own paths, including the link table's limits, which need the private state.

use super::*;
use crate::event::Discard;
use crate::grid::Links;

fn uri_at(t: &Terminal, col: u16) -> Option<String> {
    let at = t.position_at(Point { row: 0, col })?;
    let link = t.link_at(at).ok()??;
    Some(link.uri.to_owned())
}

#[test]
fn the_link_table_stops_at_its_ceiling() {
    // A small ceiling stands for the real 64 MiB: each link below costs about 1 KiB, so 15 fit.
    const CEILING: usize = 16 << 10;
    let mut t = Terminal::new(Config::new(Size::new(100, 1)));
    t.state.links = Links::with_ceiling(CEILING);
    let pad = "p".repeat(1_000);
    let mut bytes = Vec::new();
    for n in 0..40 {
        bytes.extend_from_slice(format!("\x1b]8;;{pad}{n:02}\x1b\\x").as_bytes());
    }
    t.feed(&bytes, Instant::now(), &mut Vec::new());
    let linked = (0..40).filter(|&col| uri_at(&t, col).is_some()).count();
    assert!(
        (1..40).contains(&linked),
        "{linked} cells linked: the ceiling refused none or all"
    );
    assert_eq!(
        uri_at(&t, 39),
        None,
        "past the ceiling an OSC 8 starts no link and the text prints unlinked"
    );
    let held = t.state.links.len();
    t.feed(
        format!("\x1b]8;;{pad}new\x1b\\y").as_bytes(),
        Instant::now(),
        &mut Vec::new(),
    );
    assert_eq!(t.state.links.len(), held, "the table stopped growing");

    t.feed(b"\x1b[2J\x1b[H", Instant::now(), &mut Vec::new());
    ops::sgr::collect(&mut t.state);
    t.feed(b"\x1b]8;;again\x1b\\z", Instant::now(), &mut Vec::new());
    assert_eq!(
        uri_at(&t, 0).as_deref(),
        Some("again"),
        "once the rows are cleared and collected, links work again"
    );
}

#[test]
fn interleaved_successes_do_not_defeat_the_retry_throttle() {
    const SEQUENCES: usize = 4_096;
    // Eight live links of about 8 KiB fill a 64 KiB table to within 1 KiB of its ceiling.
    let mut t = Terminal::new(Config::new(Size::new(100, 1)));
    t.state.links = Links::with_ceiling(64 << 10);
    let mut bytes = Vec::new();
    for n in 0..8 {
        let (id, uri) = (format!("{n}").repeat(4_000), "u".repeat(4_000));
        bytes.extend_from_slice(format!("\x1b]8;id={id};{uri}\x1b\\x").as_bytes());
    }
    // Then a hostile stream: a new link too big for the room left (refused), then a small new link that fits
    // (interned), over and over.
    let big = format!(
        "\x1b]8;id={};{}\x1b\\",
        "i".repeat(4_096),
        "b".repeat(4_096)
    );
    for n in 0..SEQUENCES / 2 {
        bytes.extend_from_slice(big.as_bytes());
        bytes.extend_from_slice(format!("\x1b]8;;s{n}\x1b\\").as_bytes());
    }
    t.feed(&bytes, Instant::now(), &mut Vec::new());
    let forced = t.state.links.retries();
    let bound = SEQUENCES / 1_024 + 1;
    assert!(forced >= 1, "the stream reached the ceiling");
    assert!(
        forced <= bound,
        "{forced} forced collections for {SEQUENCES} sequences, bound {bound}"
    );
}

/// A 10x3 terminal whose history holds one soft-wrapped line of 40 rows, scrolled 20 rows back into it.
fn scrolled_into_a_long_line() -> Terminal {
    let mut config = Config::new(Size::new(10, 3));
    config.scrollback = 100;
    let mut terminal = Terminal::new(config);
    let now = Instant::now();
    let line: Vec<u8> = (0..400_u16)
        .map(|i| b'a' + u8::try_from(i % 26).unwrap_or(0))
        .collect();
    terminal.feed(&line, now, &mut Discard);
    terminal.feed(b"\r\n\r\n\r\n", now, &mut Discard);
    terminal.scroll_viewport(20);
    terminal
}

fn shown(terminal: &Terminal) -> Vec<String> {
    (0..terminal.size().rows())
        .filter_map(|row| terminal.viewport_row(row).map(Row::text))
        .collect()
}

#[test]
fn a_feed_while_scrolled_back_leaves_the_view_costing_no_lookup() {
    let mut terminal = scrolled_into_a_long_line();
    let before = shown(&terminal);
    terminal.feed(b"more\r\n", Instant::now(), &mut Discard);
    assert!(
        terminal.state.viewport.costs_no_lookup(terminal.grid()),
        "a feed that changed the history locates the view's top text again"
    );
    assert_eq!(shown(&terminal), before, "the view stays on its text");
    terminal.state.viewport.check_anchor(terminal.grid());
}

#[test]
fn a_resize_while_scrolled_back_leaves_the_view_costing_no_lookup() {
    let mut terminal = scrolled_into_a_long_line();
    terminal.resize(Size::new(7, 3));
    assert!(
        terminal.state.viewport.costs_no_lookup(terminal.grid()),
        "a reflow locates the view's top text again"
    );
    terminal.state.viewport.check_anchor(terminal.grid());
}
