//! The state writer over a full scrollback: a 200x50 terminal holding 10 000 rows of mixed-style history.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::fmt::Write as _;
use std::hint::black_box;
use std::time::Instant;

use criterion::{Criterion, criterion_group, criterion_main};
use witty_vt::{Config, Size, Terminal};

const SCROLLBACK: usize = 10_000;
const ROWS: u16 = 50;
const LINES: usize = SCROLLBACK + ROWS as usize;

/// A terminal whose history is full of lines that change style every few words: colors, bold, underline, a link
/// and a wide character, so the writer writes SGR, OSC 8 and multi-byte text on every row.
fn mixed_history() -> Terminal {
    let mut config = Config::new(Size::new(200, ROWS));
    config.scrollback = SCROLLBACK;
    let mut terminal = Terminal::new(config);
    let mut text = String::new();
    for i in 0..LINES {
        let fg = 31 + i % 7;
        write!(
            text,
            "\x1b[{fg}mline {i:05}\x1b[0m \x1b[1;4mbold\x1b[0m \x1b[38;5;{}mindexed\x1b[0m ",
            i % 256
        )
        .unwrap();
        write!(
            text,
            "\x1b]8;;http://example.com/{i}\x1b\\link\x1b]8;;\x1b\\ 中文 \x1b[48;2;10;20;{}mrgb\x1b[0m",
            i % 256
        )
        .unwrap();
        text.push_str(&" filler".repeat(i % 20));
        text.push_str("\r\n");
    }
    terminal.feed(text.as_bytes(), Instant::now(), &mut Vec::new());
    assert_eq!(terminal.grid().history().len(), SCROLLBACK);
    terminal
}

fn bench(c: &mut Criterion) {
    let terminal = mixed_history();
    c.bench_function("state_as_vt_full_scrollback", |b| {
        b.iter(|| black_box(&terminal).state_as_vt());
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
