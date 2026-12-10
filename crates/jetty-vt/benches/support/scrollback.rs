//! A terminal with a full scrollback, shared by the `search` and `history` benches (both include this file by
//! path). Bench ids are compared across plans: change neither the rows nor the size.

use std::time::Instant;

use jetty_vt::{Config, Size, Terminal};

/// Lines fed: the scrollback plus one screen.
const LINES: usize = 10_050;
/// Rows of scrollback kept.
pub const SCROLLBACK: usize = 10_000;

/// A terminal whose scrollback is full; "line 00000" is its oldest held row.
pub fn full_scrollback() -> Terminal {
    let mut config = Config::new(Size::new(103, 50));
    config.scrollback = SCROLLBACK;
    let mut terminal = Terminal::new(config);
    let alphabet = "abcdefghijklmnopqrstuvwxyz".repeat(4);
    let text = (0..LINES)
        .map(|i| {
            let mut line = format!("line {i:05} ");
            line.push_str(&alphabet[..80 - line.len()]);
            line
        })
        .collect::<Vec<_>>()
        .join("\r\n");
    terminal.feed(text.as_bytes(), Instant::now(), &mut Vec::new());
    terminal
}
