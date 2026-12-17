//! Round trips: a terminal's state, written as VT and fed to a fresh terminal, observes the same.

use super::observe::assert_round_trips;
use crate::config::{Config, Size};

/// The configuration of the cell and row round trips: 10 columns, 4 rows, 6 rows of scrollback. Their inputs never
/// end with a wrap pending: the final cursor's pending wrap has its own test.
pub(super) fn small() -> Config {
    let mut config = Config::new(Size::new(10, 4));
    config.scrollback = 6;
    config
}

/// What `input`, fed to a terminal built from `config`, observes: for checking that a fixture holds what its round
/// trip is about.
pub(super) fn fed(config: &Config, input: &[u8]) -> super::observe::Observed {
    let mut source = crate::Terminal::new(config.clone());
    source.feed(input, std::time::Instant::now(), &mut crate::event::Discard);
    super::observe::observe(&source)
}

/// Feeds `input` to a terminal built from `config`, for a test that goes on to change it.
pub(super) fn terminal(config: &Config, input: &[u8]) -> crate::Terminal {
    let mut source = crate::Terminal::new(config.clone());
    source.feed(input, std::time::Instant::now(), &mut crate::event::Discard);
    source
}

/// Twelve numbered lines: on `small()` they fill the screen and its 6 rows of scrollback, and scroll 2 rows away.
pub(super) fn twelve_lines() -> Vec<u8> {
    (1..=12)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\r\n")
        .into_bytes()
}

/// The text of `t` from its first history row to its last cell, as copy extracts it.
pub(super) fn all_text(t: &crate::Terminal) -> String {
    use crate::{Point, TextProgress, TextShape};
    let size = t.size();
    let history = i64::try_from(t.grid().history().len()).unwrap_or(0);
    let from = t.position_at(Point {
        row: -history,
        col: 0,
    });
    let to = t.position_at(Point {
        row: i64::from(size.rows()) - 1,
        col: size.cols() - 1,
    });
    let (Some(mut from), Some(mut to)) = (from, to) else {
        panic!("the corners are on the screen");
    };
    let mut out = String::new();
    while let Ok(TextProgress::More { from: f, to: u }) =
        t.text(from, to, TextShape::Stream, 64, &mut out)
    {
        (from, to) = (f, u);
    }
    out
}

/// Asserts that `input` round trips and that the copy of its text does too.
#[track_caller]
pub(super) fn assert_text_round_trips(config: &Config, input: &[u8]) {
    use crate::Terminal;
    use crate::event::Discard;
    assert_round_trips(config, input);
    let now = std::time::Instant::now();
    let mut source = Terminal::new(config.clone());
    source.feed(input, now, &mut Discard);
    let mut target = Terminal::new(config.clone());
    target.feed(&source.state_as_vt(), now, &mut Discard);
    assert_eq!(
        all_text(&source),
        all_text(&target),
        "input: {}",
        input.escape_ascii()
    );
}

mod alternate;
mod carried;
mod elsewhere;
mod history_cap;
mod parser;
mod pinned;
mod rows;
mod shared;
