//! Round trips: a terminal's state, written as VT and fed to a fresh terminal, observes the same.

use super::observe::assert_round_trips;
use crate::config::{Config, Size};

#[test]
fn an_empty_terminal_round_trips() {
    assert_round_trips(&Config::new(Size::new(20, 5)), b"");
}

#[test]
fn plain_text_and_the_cursor_round_trip() {
    let config = Config::new(Size::new(20, 5));
    assert_round_trips(&config, b"hello\r\nworld");
    assert_round_trips(&config, b"hello\r\nworld\x1b[3;7H");
}
