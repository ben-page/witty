//! The scroll path: every way a row moves, and naming the rows of the screen afterwards.
//!
//! Each case feeds one payload to a 200x50 terminal over and over, so its cost is per payload byte or operation
//! and not the terminal's construction. `lines`, `wrapped` and `alternate_lines` scroll the whole screen, the first
//! two into a full history; `region_*` scroll under a pinned last row; the others open rows at the top or in the
//! middle. Bench ids are compared across plans: change neither the ids nor the payloads.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use witty_vt::{Config, Discard, Point, Size, Terminal};

const COLS: u16 = 200;
const ROWS: u16 = 50;
const SCROLLBACK: usize = 10_000;
/// How often each payload repeats its unit.
const REPEATS: usize = 20_000;

/// Fills the screen and the history, so that every later scroll evicts a row.
fn terminal(setup: &[u8]) -> Terminal {
    let mut config = Config::new(Size::new(COLS, ROWS));
    config.scrollback = SCROLLBACK;
    let mut terminal = Terminal::new(config);
    feed(&mut terminal, &b"filler\r\n".repeat(2 * SCROLLBACK));
    assert_eq!(terminal.grid().history().len(), SCROLLBACK);
    feed(&mut terminal, setup);
    terminal
}

fn feed(terminal: &mut Terminal, bytes: &[u8]) {
    terminal.feed(bytes, Instant::now(), &mut Discard);
}

/// A case: its id, the bytes that set the terminal up, and the unit its payload repeats.
type Case = (&'static str, &'static [u8], &'static [u8]);

const CASES: [Case; 10] = [
    ("lines", b"", b"y\r\n"),
    ("wrapped", b"", &[b'x'; COLS as usize]),
    ("alternate_lines", b"\x1b[?1049h\x1b[50H", b"y\r\n"),
    ("region_lines", b"\x1b[1;49r\x1b[49H", b"y\r\n"),
    (
        "region_wrapped",
        b"\x1b[1;49r\x1b[49H",
        &[b'x'; COLS as usize],
    ),
    ("reverse_index", b"\x1b[H", b"\x1bMy\r"),
    ("region_reverse_index", b"\x1b[2;49r\x1b[2H", b"\x1bMy\r"),
    (
        "alternate_down_and_up",
        b"\x1b[?1049h",
        b"\x1b[H\x1bMa\x1b[50H\nb",
    ),
    ("scroll_up_and_down", b"\x1b[2;49r", b"\x1b[3S\x1b[3T"),
    (
        "insert_and_delete_lines",
        b"\x1b[1;49r\x1b[20H",
        b"\x1b[2L\x1b[2M",
    ),
];

fn moves(c: &mut Criterion) {
    let mut group = c.benchmark_group("scroll");
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(2));
    group.throughput(Throughput::Elements(REPEATS as u64));
    for (name, setup, unit) in CASES {
        let mut state = None;
        group.bench_function(name, |b| {
            let (terminal, payload) =
                state.get_or_insert_with(|| (terminal(setup), unit.repeat(REPEATS)));
            b.iter(|| feed(terminal, black_box(payload)));
        });
    }
    group.finish();
}

/// Names every row of the screen, as each frame does, and finds each name again.
fn names(c: &mut Criterion) {
    let mut group = c.benchmark_group("positions");
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(2));
    let mut state = None;
    group.bench_function("row_starts_and_locate", |b| {
        let terminal = state.get_or_insert_with(|| terminal(b""));
        b.iter(|| {
            for row in 0..i64::from(ROWS) {
                let point = Point { row, col: 0 };
                let at = terminal.position_at(black_box(point)).unwrap();
                assert_eq!(terminal.locate(at), Some(point));
            }
        });
    });
    group.finish();
}

criterion_group!(benches, moves, names);
criterion_main!(benches);
