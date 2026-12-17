//! Costs that grow with the scrollback or with one logical line's rows (#251): reading the viewport and its text
//! inside a long soft-wrapped line, reflowing a history, collecting styles under a truecolor animation, a word span
//! over an unbroken token, and a zero-width lookup. All go through `Terminal`'s public API.
//!
//! Each bench builds its state on first use (so `--exact <id>` builds only its own) and outside the timed region.
//! A state that does not hold what its bench needs fails, naming it.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

#[path = "support/scrollback.rs"]
mod scrollback;

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::measurement::WallTime;
use criterion::{BenchmarkGroup, Criterion, SamplingMode, criterion_group, criterion_main};
use witty_vt::{
    Config, Discard, Point, Position, ScreenKind, Size, SpanKind, SpanStep, Terminal, TextProgress,
    TextRange, TextShape,
};
use scrollback::{SCROLLBACK, full_scrollback};

/// The size of every terminal but the style benches' (theirs is `full_scrollback`'s).
const COLS: u16 = 200;
const ROWS: u16 = 50;
/// The width a reflow narrows to and widens back from.
const NARROW: u16 = 100;

/// The timing every group uses: short, so one A/B of the whole target stays near ten minutes.
fn timed<'c>(c: &'c mut Criterion, name: &str) -> BenchmarkGroup<'c, WallTime> {
    let mut group = c.benchmark_group(name);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(3));
    group
}

fn terminal(cols: u16, scrollback: usize) -> Terminal {
    let mut config = Config::new(Size::new(cols, ROWS));
    config.scrollback = scrollback;
    Terminal::new(config)
}

/// The history row `index` places after the oldest, as a point.
fn history_point(terminal: &Terminal, index: usize, col: u16) -> Point {
    let held = terminal.grid().history().len();
    Point {
        row: i64::try_from(index).unwrap() - i64::try_from(held).unwrap(),
        col,
    }
}

// ---- a long soft-wrapped line ----------------------------------------------------------------------------------

const MIB: usize = 1 << 20;
const BASE64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// A terminal whose history is one line of `bytes` of base64, soft-wrapped at 200 columns, with the view scrolled
/// so that its 50 rows are the middle of that line. Returns the first and last positions of the viewport's text.
fn long_line(bytes: usize) -> (Terminal, Position, Position) {
    let line_rows = bytes.div_ceil(usize::from(COLS));
    let mut terminal = terminal(COLS, line_rows + usize::from(ROWS));
    let mut text: Vec<u8> = BASE64.iter().copied().cycle().take(bytes).collect();
    // End the line, then push all of it into history.
    text.extend(b"\r\n".repeat(usize::from(ROWS)));
    terminal.feed(&text, Instant::now(), &mut Discard);
    let held = terminal.grid().history().len();
    assert_eq!(
        held, line_rows,
        "the {bytes}-byte line should fill the history exactly"
    );
    let top = line_rows / 2 - usize::from(ROWS) / 2;
    let offset = held - top;
    terminal.scroll_viewport(i64::try_from(offset).unwrap());
    assert_eq!(
        terminal.viewport_offset(),
        offset,
        "the view should be scrolled to the middle of the line"
    );
    for row in 0..ROWS {
        let shown = terminal.viewport_row(row).expect("a viewport row");
        assert!(
            shown.wraps(),
            "viewport row {row} should be inside the soft-wrapped line"
        );
    }
    let from = terminal
        .position_at(history_point(&terminal, top, 0))
        .expect("the viewport's first cell");
    let to = terminal
        .position_at(history_point(
            &terminal,
            top + usize::from(ROWS) - 1,
            COLS - 1,
        ))
        .expect("the viewport's last cell");
    (terminal, from, to)
}

/// Reads every viewport row, as a snapshot does.
fn read_viewport(terminal: &Terminal) {
    for row in 0..ROWS {
        black_box(terminal.viewport_row(black_box(row)));
    }
}

/// The viewport's text through the public `text` query.
fn viewport_text(terminal: &Terminal, from: Position, to: Position, out: &mut String) {
    out.clear();
    let progress = terminal
        .text(
            from,
            black_box(to),
            TextShape::Stream,
            2 * usize::from(ROWS),
            out,
        )
        .unwrap();
    assert_eq!(progress, TextProgress::Done);
}

fn history(c: &mut Criterion) {
    let mut group = timed(c, "history");
    for (name, bytes) in [("long_line", MIB), ("4mib_line", 4 * MIB)] {
        let mut state = None;
        group.bench_function(format!("viewport_rows_in_{name}"), |b| {
            let (terminal, _, _) = state.get_or_insert_with(|| long_line(bytes));
            b.iter(|| read_viewport(terminal));
        });
        let mut state = None;
        group.bench_function(format!("text_in_{name}"), |b| {
            let (terminal, from, to) = state.get_or_insert_with(|| {
                let (terminal, from, to) = long_line(bytes);
                let mut out = String::new();
                viewport_text(&terminal, from, to, &mut out);
                assert_eq!(
                    out.len(),
                    usize::from(ROWS) * usize::from(COLS),
                    "the viewport's text should be its 50 full rows"
                );
                (terminal, from, to)
            });
            let mut out = String::new();
            b.iter(|| viewport_text(terminal, *from, *to, &mut out));
        });
    }
    group.finish();
}

// ---- reflow ----------------------------------------------------------------------------------------------------

/// The width of a short line, which fits both `NARROW` and `COLS`: a reflow need not rewrap it.
const SHORT: usize = 80;
/// The width of a wide line, between `NARROW` and `COLS`: every narrowing and widening rewraps it.
const WIDE: usize = 150;

/// `count` numbered lines of `width` characters.
fn numbered_lines(count: usize, width: usize) -> Vec<u8> {
    let alphabet = "abcdefghijklmnopqrstuvwxyz".repeat(width.div_ceil(26));
    let mut text = String::new();
    for i in 0..count {
        let start = text.len();
        write!(text, "line {i:07} ").unwrap();
        let used = text.len() - start;
        text.push_str(&alphabet[..width - used]);
        text.push_str("\r\n");
    }
    text.truncate(text.len() - 2);
    text.into_bytes()
}

/// A 200x50 terminal whose history holds `held` rows of `width`-character lines under a cap of `cap` rows; with
/// `held == cap`, as many lines again were evicted first.
fn lines_history(held: usize, cap: usize, width: usize) -> Terminal {
    let mut terminal = terminal(COLS, cap);
    let evicted = if held == cap { cap } else { 0 };
    let lines = numbered_lines(evicted + held + usize::from(ROWS), width);
    terminal.feed(&lines, Instant::now(), &mut Discard);
    assert_eq!(
        terminal.grid().history().len(),
        held,
        "the history should hold {held} rows of {width}-character lines (cap {cap})"
    );
    terminal
}

/// Narrows to 100 columns and widens back to 200.
fn narrow_widen(terminal: &mut Terminal) {
    terminal.resize(Size::new(NARROW, ROWS));
    terminal.resize(Size::new(COLS, ROWS));
}

/// `lines_history`, checked to come back unchanged from one narrowing and widening, so iterations can reuse it.
///
/// Wide lines are narrowed and widened once first: at `NARROW` columns the screen's own lines take more rows than it
/// has, and widening leaves those pushed into history there. They are then checked to take two rows each while
/// narrow, so every iteration rewraps every line.
fn reflow_state(held: usize, cap: usize, width: usize) -> Terminal {
    let mut terminal = lines_history(held, cap, width);
    let wide = width > usize::from(NARROW);
    if wide {
        narrow_widen(&mut terminal);
    }
    let held = terminal.grid().history().len();
    let cursor = terminal.cursor();
    terminal.resize(Size::new(NARROW, ROWS));
    if wide {
        let narrow = terminal.grid().history().len();
        assert!(
            narrow >= 2 * held,
            "at {NARROW} columns every {width}-character line should take two rows: {narrow} rows for {held}"
        );
    }
    terminal.resize(Size::new(COLS, ROWS));
    assert_eq!(
        terminal.grid().history().len(),
        held,
        "narrowing and widening should keep the {held} rows of history"
    );
    assert_eq!(
        terminal.cursor(),
        cursor,
        "narrowing and widening should keep the cursor"
    );
    terminal
}

/// The largest history `resize/narrow_widen_<n>k` runs, sized to stay under 512 MiB of RSS.
const LARGE_HISTORY: usize = 100_000;

fn resize(c: &mut Criterion) {
    let mut group = timed(c, "resize");
    group.sampling_mode(SamplingMode::Flat);
    let large = LARGE_HISTORY / 1000;
    // The short-line ids are a reflow's best case, lines no width rewraps; the wide-line ids rewrap every line.
    let cases = [
        ("narrow_widen_10k".to_owned(), 10_000, 20_000, SHORT, 100),
        (
            format!("narrow_widen_{large}k"),
            LARGE_HISTORY,
            2 * LARGE_HISTORY,
            SHORT,
            10,
        ),
        (
            "at_cap_narrow_widen_10k".to_owned(),
            10_000,
            10_000,
            SHORT,
            100,
        ),
        (
            "narrow_widen_wide_lines_10k".to_owned(),
            10_000,
            20_000,
            WIDE,
            100,
        ),
        (
            format!("narrow_widen_wide_lines_{large}k"),
            LARGE_HISTORY,
            2 * LARGE_HISTORY,
            WIDE,
            10,
        ),
    ];
    for (name, held, cap, width, samples) in cases {
        group.sample_size(samples);
        let mut state = None;
        group.bench_function(name, |b| {
            let terminal = state.get_or_insert_with(|| reflow_state(held, cap, width));
            b.iter(|| narrow_widen(terminal));
        });
    }
    group.finish();
}

// ---- style collection under a truecolor animation --------------------------------------------------------------

/// Frames precomputed; more than a collection's interval, so a frame's colours were freed before it comes back.
const FRAMES: usize = 32;

fn rgb(n: usize) -> (u8, u8, u8) {
    let [_, r, g, b] = u32::try_from(n).unwrap().to_be_bytes();
    (r, g, b)
}

/// Frames of a truecolor video drawn in half blocks (as `chafa` or `mpv --vo=tct` draw): every cell sets its own
/// 24-bit foreground and background, and no colour repeats across the frames. Each cell interns two new styles (the
/// pen and its background-only erase style).
fn animation(size: Size) -> Vec<Vec<u8>> {
    let cells = usize::from(size.cols()) * usize::from(size.rows());
    (0..FRAMES)
        .map(|frame| {
            let mut out = String::from("\x1b[H");
            for cell in 0..cells {
                let n = 2 * (frame * cells + cell);
                let (fr, fg, fb) = rgb(n);
                let (br, bg, bb) = rgb(n + 1);
                write!(out, "\x1b[38;2;{fr};{fg};{fb};48;2;{br};{bg};{bb}m\u{2580}").unwrap();
            }
            out.push_str("\x1b[0m");
            out.into_bytes()
        })
        .collect()
}

/// `primary` on the alternate screen, with the animation played once through, checked to have collected styles.
fn animating(mut terminal: Terminal) -> (Terminal, Vec<Vec<u8>>) {
    terminal.feed(b"\x1b[?1049h", Instant::now(), &mut Discard);
    assert_eq!(
        terminal.screen_kind(),
        ScreenKind::Alternate,
        "the animation should run on the alternate screen"
    );
    let frames = animation(terminal.size());
    let mut collections = 0;
    let mut before = terminal.styles().len();
    for frame in &frames {
        terminal.feed(frame, Instant::now(), &mut Discard);
        let after = terminal.styles().len();
        collections += usize::from(after < before);
        before = after;
    }
    assert!(
        collections > 0,
        "the animation should trigger a style collection within {FRAMES} frames"
    );
    (terminal, frames)
}

/// `full_scrollback`'s terminal: a primary history at its cap.
fn full_primary() -> Terminal {
    let terminal = full_scrollback();
    assert_eq!(
        terminal.grid().history().len(),
        SCROLLBACK,
        "the primary history should be full"
    );
    terminal
}

/// The same terminal with nothing in its history.
fn empty_primary() -> Terminal {
    let mut config = Config::new(full_scrollback().size());
    config.scrollback = SCROLLBACK;
    let terminal = Terminal::new(config);
    assert!(
        terminal.grid().history().is_empty(),
        "the primary history should be empty"
    );
    terminal
}

/// One bench id: the animation over the primary terminal `primary` builds; one iteration feeds one frame.
fn churn(group: &mut BenchmarkGroup<'_, WallTime>, name: &str, primary: fn() -> Terminal) {
    let mut state = None;
    let mut next = 0;
    group.bench_function(name, |b| {
        let (terminal, frames) = state.get_or_insert_with(|| animating(primary()));
        let now = Instant::now();
        b.iter(|| {
            terminal.feed(&frames[next % FRAMES], now, &mut Discard);
            next += 1;
        });
    });
}

fn styles(c: &mut Criterion) {
    let mut group = timed(c, "styles");
    // About 45 frames per sample, so each sample holds several collections (one every ~6 frames).
    group.sampling_mode(SamplingMode::Flat);
    group.sample_size(20);
    churn(&mut group, "truecolor_churn_full_history", full_primary);
    churn(&mut group, "truecolor_churn_empty_history", empty_primary);
    group.finish();
}

// ---- a word span over an unbroken token ------------------------------------------------------------------------

const TOKEN_ROWS: usize = 10_000;
/// The row budget a word span is given: the server's `QUERY_BUDGET_ROWS`, its rows under one take of the lock.
const SPAN_BUDGET_ROWS: usize = 512;
const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// A history that is one alphanumeric token of 10,000 rows, and a position in its middle; a word span there stops
/// at its budget.
fn unbroken_token() -> (Terminal, Position) {
    let mut terminal = terminal(COLS, TOKEN_ROWS);
    let mut text: Vec<u8> = ALNUM
        .iter()
        .copied()
        .cycle()
        .take(TOKEN_ROWS * usize::from(COLS))
        .collect();
    text.extend(b"\r\n".repeat(usize::from(ROWS)));
    terminal.feed(&text, Instant::now(), &mut Discard);
    assert_eq!(
        terminal.grid().history().len(),
        TOKEN_ROWS,
        "the token should fill the history"
    );
    let at = terminal
        .position_at(history_point(&terminal, TOKEN_ROWS / 2, COLS / 2))
        .expect("the token's middle cell");
    let span = terminal
        .span(at, SpanKind::Word, "", SPAN_BUDGET_ROWS)
        .unwrap();
    assert!(matches!(span, SpanStep::More(_)));
    let range = walk_word(&terminal, at);
    assert_eq!(
        terminal.locate(range.start),
        Some(history_point(&terminal, 0, 0))
    );
    assert_eq!(
        terminal.locate(range.end),
        Some(history_point(&terminal, TOKEN_ROWS - 1, COLS - 1))
    );
    (terminal, at)
}

fn walk_word(terminal: &Terminal, at: Position) -> TextRange {
    let mut step = terminal
        .span(at, SpanKind::Word, "", SPAN_BUDGET_ROWS)
        .unwrap();
    loop {
        match step {
            SpanStep::Done(range) => return range,
            SpanStep::More(walk) => step = terminal.walk_word(&walk, "", SPAN_BUDGET_ROWS).unwrap(),
        }
    }
}

fn span(c: &mut Criterion) {
    let mut group = timed(c, "span");
    group.sampling_mode(SamplingMode::Flat);
    let mut state = None;
    group.bench_function("word_unbroken_10k_rows", |b| {
        let (terminal, at) = state.get_or_insert_with(unbroken_token);
        b.iter(|| {
            terminal
                .span(black_box(*at), SpanKind::Word, "", SPAN_BUDGET_ROWS)
                .unwrap()
        });
    });
    group.bench_function("word_walk_10k_rows", |b| {
        let (terminal, at) = state.get_or_insert_with(unbroken_token);
        b.iter(|| walk_word(terminal, black_box(*at)));
    });
    group.finish();
}

// ---- a zero-width lookup ---------------------------------------------------------------------------------------

/// The most zero-width marks a row's side table is searched through here: one per column of the row's last 32.
const MARKED: u16 = 32;

/// A 200-column row whose last 32 cells each carry a combining acute accent.
fn marked_row() -> Terminal {
    let mut terminal = terminal(COLS, 0);
    let mut text = "x".repeat(usize::from(COLS - MARKED));
    text.push_str(&"e\u{301}".repeat(usize::from(MARKED)));
    terminal.feed(text.as_bytes(), Instant::now(), &mut Discard);
    let row = terminal.viewport_row(0).expect("screen row 0");
    let marked = (0..usize::from(COLS))
        .filter(|&col| !row.zero_width(col).is_empty())
        .count();
    assert_eq!(
        marked,
        usize::from(MARKED),
        "row 0 should have {MARKED} cells with a zero-width mark"
    );
    assert_eq!(
        row.zero_width(usize::from(COLS - 1)),
        "\u{301}",
        "the last cell should carry the 32nd mark"
    );
    terminal
}

fn row(c: &mut Criterion) {
    let mut group = timed(c, "row");
    let mut state = None;
    group.bench_function("zero_width_last_of_32", |b| {
        let terminal = state.get_or_insert_with(marked_row);
        let row = terminal.viewport_row(0).expect("screen row 0");
        let last = usize::from(COLS - 1);
        b.iter(|| black_box(row).zero_width(black_box(last)).len());
    });
    group.finish();
}

criterion_group!(benches, history, resize, styles, span, row);
criterion_main!(benches);
