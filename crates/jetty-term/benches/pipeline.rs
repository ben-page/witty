//! Hot-path benches for the server side: parsing PTY output, building and encoding a screen
//! update, writing its frame, and extracting selection text.
//!
//! The `bare` parse arm is the `jetty-vt` engine alone, fed into a discarding sink; `term_state`
//! adds `jetty-term`'s policies on top. `shared_4k` parses through the [`SharedTerm`] the PTY reader
//! uses, taking its lock once per 4 KiB read, so it also times what each release of the lock costs.
//!
//! The parse payloads follow the vtebench scripts after the tty's ONLCR (`\n` becomes `\r\n`).
//! Setup stays outside the timed region; ids are compared across plans, so do not rename them.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]
// Benchmarks fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]

use std::hint::black_box;
use std::io;
use std::time::{Duration, Instant};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use jetty_protocol::{
    Pos, PosRange, RowBuilder, SearchFrom, SearchQuery, ServerMsg, TermUpdate, write_msg,
};
use jetty_term::ports::SharedTerm;
use jetty_term::{Chunk, DamageKind, EventBatch, RawRows, Search, TermState, encode_rows};
use jetty_vt::{Config, Discard, Size, Terminal};

// The payload generators, shared with `vt-diff`.
#[allow(dead_code, missing_docs)]
#[path = "../../jetty-vt/benches/support/payloads.rs"]
mod payloads;

const SCROLLBACK: usize = 10_000;

#[derive(Clone, Copy)]
enum Case {
    Scrolling,
    ScrollingFullscreen,
    DenseCells,
    Text,
}

impl Case {
    const ALL: [(Case, &'static str); 4] = [
        (Case::Scrolling, "scrolling"),
        (Case::ScrollingFullscreen, "scrolling_fullscreen"),
        (Case::DenseCells, "dense_cells"),
        (Case::Text, "text"),
    ];
}

/// About 1 MiB of terminal output for `case` on a `cols` x `rows` screen.
fn payload(case: Case, cols: u16, rows: u16) -> Vec<u8> {
    let (cols, rows) = (usize::from(cols), usize::from(rows));
    match case {
        Case::Scrolling => payloads::scrolling(),
        Case::ScrollingFullscreen => payloads::scrolling_fullscreen(cols),
        Case::DenseCells => payloads::dense_cells(cols, rows),
        Case::Text => payloads::text(),
    }
}

/// A bare `jetty-vt` terminal with the same screen and scrollback as `TermState`'s.
fn bare_term(cols: u16, rows: u16) -> Terminal {
    let mut config = Config::new(Size::new(cols, rows));
    config.scrollback = SCROLLBACK;
    Terminal::new(config)
}

fn parse(c: &mut Criterion) {
    let mut group = c.benchmark_group("parse");
    for (case, name) in Case::ALL {
        let bytes = payload(case, 103, 28);
        group.throughput(Throughput::Bytes(bytes.len() as u64));
        let mut term = bare_term(103, 28);
        let now = Instant::now();
        group.bench_function(format!("{name}/bare"), |b| {
            b.iter(|| term.feed(black_box(&bytes), now, &mut Discard));
        });
        let mut state = TermState::new(103, 28, SCROLLBACK);
        let mut events = EventBatch::new();
        group.bench_function(format!("{name}/term_state"), |b| {
            b.iter(|| {
                events.clear();
                state.feed(black_box(&bytes), now, &mut events);
            });
        });
    }
    shared_parse(&mut group);
    group.finish();
}

/// The bytes one read of the PTY returns in the `shared_4k` arm.
const READ: usize = 4096;

/// The text payload parsed through a [`SharedTerm`], one [`SharedTerm::with`] per [`READ`] bytes.
fn shared_parse(group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>) {
    let bytes = payload(Case::Text, 103, 28);
    group.throughput(Throughput::Bytes(bytes.len() as u64));
    let shared = SharedTerm::new(TermState::new(103, 28, SCROLLBACK));
    let mut events = EventBatch::new();
    let now = Instant::now();
    group.bench_function("text/shared_4k", |b| {
        b.iter(|| {
            events.clear();
            for read in black_box(&bytes).chunks(READ) {
                shared.with(|state| state.feed(read, now, &mut events));
            }
        });
    });
}

/// A terminal of `cols` x `rows` with history and a screenful of mixed styles.
fn filled_state(cols: u16, rows: u16) -> TermState {
    let mut state = TermState::new(cols, rows, SCROLLBACK);
    let mut events = EventBatch::new();
    let now = Instant::now();
    state.feed(&b"\r\n".repeat(100), now, &mut events);
    state.feed(&payload(Case::DenseCells, cols, rows), now, &mut events);
    state
}

/// Full-damage update path: `take_damage`, `snapshot_rows`, `encode_rows`.
fn update(c: &mut Criterion) {
    let mut group = c.benchmark_group("update");
    for (cols, rows) in [(103u16, 28u16), (200, 50)] {
        let mut state = filled_state(cols, rows);
        let mut damage = Vec::new();
        let mut raw = RawRows::new();
        let mut builder = RowBuilder::new();
        let mut encoded = Vec::new();
        let mut up = true;
        group.bench_function(format!("full_{cols}x{rows}"), |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for _ in 0..iters {
                    // Untimed: a viewport scroll makes the next damage Full.
                    state.scroll(if up { 1 } else { -1 });
                    up = !up;
                    let start = Instant::now();
                    let kind = state.take_damage(start, &mut damage);
                    state.snapshot_rows(&damage, &mut raw);
                    encoded.clear();
                    encode_rows(&raw, &mut builder, &mut encoded);
                    total += start.elapsed();
                    assert_eq!(kind, DamageKind::Full);
                    black_box(&encoded);
                }
                total
            });
        });
    }
    one_row_update(&mut group);
    group.finish();
}

/// Row 25 of a 200-column screen rewritten in `letter`, every cell in its own colours as
/// `filled_state`'s screen is.
fn one_row_write(letter: u8) -> Vec<u8> {
    let mut out = b"\x1b[25;1H".to_vec();
    for column in 1..=200usize {
        let fg = column % 156 + 100;
        let bg = 255 - column % 156 + 100;
        out.extend_from_slice(format!("\x1b[38;5;{fg};48;5;{bg};1;3;4m").as_bytes());
        out.push(letter);
    }
    out
}

/// A filled 200x50 screen whose fill's damage is taken, and the two writes that rewrite its row 25.
fn one_row_state() -> (TermState, [Vec<u8>; 2]) {
    let mut state = filled_state(200, 50);
    state.take_damage(Instant::now(), &mut Vec::new());
    (state, [one_row_write(b'x'), one_row_write(b'y')])
}

/// One-row update path: one row of a filled 200x50 screen changes, then `take_damage`,
/// `snapshot_rows`, `encode_rows`, as the session that takes the damage does.
fn one_row_update(group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>) {
    let (mut state, writes) = one_row_state();
    let mut events = EventBatch::new();
    let mut damage = Vec::new();
    let mut raw = RawRows::new();
    let mut builder = RowBuilder::new();
    let mut encoded = Vec::new();
    let mut turn = 0usize;
    let now = Instant::now();
    group.bench_function("one_row_200x50", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                // Untimed: the write is parsing, which `parse/*` measures. The letter alternates,
                // so every iteration really changes the row.
                events.clear();
                state.feed(&writes[turn % 2], now, &mut events);
                turn += 1;
                let start = Instant::now();
                let kind = state.take_damage(start, &mut damage);
                state.snapshot_rows(&damage, &mut raw);
                encode_rows(&raw, &mut builder, &mut encoded);
                total += start.elapsed();
                assert_eq!(
                    (kind, damage.as_slice()),
                    (DamageKind::Partial, &[24u16][..])
                );
                black_box(&encoded);
            }
            total
        });
    });
}

/// `write_msg` of a full 200x50 update, and of a one-row one, into a sink.
fn frame(c: &mut Criterion) {
    let mut state = filled_state(200, 50);
    let mut damage = Vec::new();
    let mut raw = RawRows::new();
    let mut builder = RowBuilder::new();
    let mut encoded = Vec::new();
    state.take_damage(Instant::now(), &mut damage);
    state.snapshot_rows(&damage, &mut raw);
    encode_rows(&raw, &mut builder, &mut encoded);
    let mut update = TermUpdate::default();
    update.cols = 200;
    update.rows = 50;
    update.full = true;
    update.changed = encoded;
    update.cursor = state.cursor();
    let msg = ServerMsg::TermUpdate(update);
    let mut sink = io::sink();
    c.bench_function("frame/full_200x50", |b| {
        b.iter(|| write_msg(&mut sink, black_box(&msg)).unwrap());
    });

    // One changed row of a filled 200x50 screen, its header filled from the state as the
    // session's `snapshot` does. Its row starts did not change, so it carries none (#468), as
    // the session sends it; `_without_row_starts` is now the same frame, its id kept so runs
    // before #468 (where it measured the starts' share) compare with runs after.
    let (mut state, writes) = one_row_state();
    let now = Instant::now();
    state.feed(&writes[0], now, &mut EventBatch::new());
    assert_eq!(state.take_damage(now, &mut damage), DamageKind::Partial);
    assert_eq!(damage, [24]);
    state.snapshot_rows(&damage, &mut raw);
    encoded = Vec::new();
    encode_rows(&raw, &mut builder, &mut encoded);
    let mut update = TermUpdate::default();
    update.seq = 1;
    update.cols = 200;
    update.rows = 50;
    update.changed = encoded;
    update.cursor = state.cursor();
    update.modes = state.modes();
    update.viewport_offset = state.viewport_offset();
    update.history = state.history();
    update.oldest = state.oldest();
    let mut starts = Vec::new();
    state.row_starts(&mut starts);
    assert_eq!(starts.len(), 50, "a row start per viewport row");
    let mut changed = update.clone();
    changed.row_starts = Some(starts);
    let one_row = ServerMsg::TermUpdate(update);
    let one_row_bare = one_row.clone();
    let (mut without, mut with) = (Vec::new(), Vec::new());
    write_msg(&mut without, &one_row).unwrap();
    write_msg(&mut with, &ServerMsg::TermUpdate(changed)).unwrap();
    eprintln!(
        "frame/one_row_200x50: {} bytes; {} more when its row starts changed",
        without.len(),
        with.len() - without.len()
    );
    c.bench_function("frame/one_row_200x50", |b| {
        b.iter(|| write_msg(&mut sink, black_box(&one_row)).unwrap());
    });
    c.bench_function("frame/one_row_200x50_without_row_starts", |b| {
        b.iter(|| write_msg(&mut sink, black_box(&one_row_bare)).unwrap());
    });
}

/// Rows per `search_chunk` call, as `router/queries.rs` searches.
const SEARCH_CHUNK: usize = 512;

/// Runs `search` to its end from `from`: the match found and the chunks it took.
fn search_all(
    state: &TermState,
    search: &Search,
    mut from: SearchFrom,
) -> (Option<PosRange>, usize) {
    let mut chunks = 0;
    loop {
        chunks += 1;
        match state.search_chunk(search, from, SEARCH_CHUNK).unwrap() {
            Chunk::More(next) => from = SearchFrom::At(next),
            Chunk::Done(found) => break (found, chunks),
        }
    }
}

/// Selection text and search over a 10,000-line history at 200x50.
fn select(c: &mut Criterion) {
    let (cols, rows) = (200u16, 50u16);
    let mut state = TermState::new(cols, rows, SCROLLBACK);
    let mut events = EventBatch::new();
    let mut line: Vec<u8> = (0..199u8).map(|i| b'a' + i % 26).collect();
    line.extend_from_slice(b"\r\n");
    state.feed(&line.repeat(SCROLLBACK + 100), Instant::now(), &mut events);
    assert!(state.history() as usize >= SCROLLBACK);
    let mut starts = Vec::new();
    state.row_starts(&mut starts);
    let last = *starts.last().expect("a viewport row");
    let range = PosRange::new(state.oldest(), Pos::new(last.screen, last.line, u32::MAX));
    let mut group = c.benchmark_group("select");
    group.bench_function("text_between_10k_x_200", |b| {
        b.iter(|| {
            let mut out = String::new();
            let mut from = range.start;
            while let Ok(Chunk::More(next)) = state.text_chunk(
                PosRange::new(from, black_box(range.end)),
                false,
                512,
                &mut out,
            ) {
                from = next;
            }
            out
        });
    });
    // A pattern absent from every line, searched backward from the last viewport row in 512-row
    // chunks as `router/queries.rs` does, so every line of the history is visited.
    let query = SearchQuery::new(
        jetty_protocol::WireText::try_new("needle").unwrap(),
        Pos::new(last.screen, last.line, u32::MAX),
    );
    let search = Search::new(&query).unwrap();
    let (found, chunks) = search_all(&state, &search, query.from);
    assert!(
        found.is_none(),
        "the search pattern must be absent from every line, or the bench times an early return"
    );
    // Each line is one row (199 characters in 200 columns), so each `More` call visits exactly
    // `SEARCH_CHUNK` rows and a full search takes at least this many calls.
    let lines = state.history() as usize + usize::from(rows);
    assert!(
        chunks >= lines.div_ceil(SEARCH_CHUNK),
        "the search must visit every line of history and screen: {chunks} chunks for {lines} lines"
    );
    group.bench_function("search_10k_x_200", |b| {
        b.iter(|| search_all(&state, &search, black_box(query.from)).0);
    });
    group.finish();
}

criterion_group!(benches, parse, update, frame, select);
criterion_main!(benches);
