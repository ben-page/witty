//! Tests of `Terminal`'s own paths, including the link table's limits, which need the private state.

use super::*;
use crate::event::Discard;
use crate::grid::Links;

fn uri_at(t: &Terminal, col: u16) -> Option<String> {
    uri_on(t, 0, col)
}

fn uri_on(t: &Terminal, row: i64, col: u16) -> Option<String> {
    let at = t.position_at(Point { row, col })?;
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

#[test]
fn distinct_links_are_collected() {
    const COLS: u16 = 80;
    const ROWS: u16 = 24;
    const SCROLLBACK: usize = 1_000;
    let mut config = Config::new(Size::new(COLS, ROWS));
    config.scrollback = SCROLLBACK;
    let mut t = Terminal::new(config);
    let mut chunk = Vec::new();
    for batch in 0..100 {
        chunk.clear();
        for line in 0..1_000 {
            let n = batch * 1_000 + line;
            chunk.extend_from_slice(
                format!("\x1b]8;;https://example.com/{n}\x1b\\line {n}\x1b]8;;\x1b\\\r\n")
                    .as_bytes(),
            );
        }
        t.feed(&chunk, Instant::now(), &mut Vec::new());
    }
    // Bound on the styles: a collection runs once the table passes its trigger, max(COLLECT_FLOOR, 2 * live,
    // live + walked / WALK_PER_STYLE) as of the last collection, and the pen that crosses it is interned first, so
    // the table holds at most that + 1. Every live style is referenced by a held cell or by a pen (each screen's
    // pen and erase style, live and saved: 8), plus the default: live <= cells + 8 + 1, and a collection walks
    // the cells and the pens. Without collection the table would hold all 100 000 links' styles.
    // The link table collects (with the styles) once its bytes pass max(4 MiB, 2 * held), and when the styles
    // do. 100 000 short URIs are under the byte floor, so here the styles' trigger collected the links: the
    // table is seen below the 100 000 interned, and a forced collection leaves only the links a held cell uses.
    let cells = (SCROLLBACK + usize::from(ROWS)) * usize::from(COLS);
    let live = cells + 8 + 1;
    let walked = cells + 8;
    let bound = crate::grid::COLLECT_FLOOR
        .max(2 * live)
        .max(live + walked / Styles::WALK_PER_STYLE)
        + 1;
    let held = t.styles().len();
    assert!(held <= bound, "{held} styles held, bound {bound}");
    assert!(
        held < 100_000,
        "{held} styles held: they were not collected"
    );
    let links = t.state.links.len();
    assert!(
        links < 100_000,
        "{links} links held: the link table did not collect on its own"
    );
    ops::sgr::collect(&mut t.state);
    let kept = t.state.links.len();
    let most = SCROLLBACK + usize::from(ROWS) + 8;
    assert!(
        kept <= most,
        "{kept} links held after a collection, at most {most} are in use"
    );
    let oldest = -i64::try_from(t.grid().history().len()).unwrap_or(0);
    let text: String = t
        .grid()
        .history()
        .get(0)
        .expect("history is full")
        .cells()
        .iter()
        .map(|c| c.ch())
        .collect();
    let n = text.trim().strip_prefix("line ").expect("a line of output");
    assert_eq!(
        uri_on(&t, oldest, 0),
        Some(format!("https://example.com/{n}")),
        "the oldest held row keeps its link"
    );
    assert_eq!(
        uri_on(&t, i64::from(ROWS) - 2, 0).as_deref(),
        Some("https://example.com/99999")
    );
}
