//! A handoff keeps flags on both screens and in history.
use super::{small, terminal};
use crate::Size;
use crate::event::Discard;
use crate::state_vt::observe::assert_terminal_round_trips;
use std::time::Instant;

#[test]
fn elsewhere_round_trips_even_without_marks() {
    for (cols, rows, input) in [
        (
            10,
            4,
            "history\r\n123456789中\r\n\x1b]7;file:///work\x07\x1b]633;A\x07marked\r\n \r\x1b[?47hother\x1b[?47l",
        ),
        (1, 4, "abc"),
        (4, 1, "a\r\nbcdef"),
    ] {
        let mut config = small();
        config.size = Size::new(cols, rows);
        let mut source = terminal(&config, b"");
        source.set_elsewhere(true);
        source.feed(input.as_bytes(), Instant::now(), &mut Discard);
        assert!(source.grid().rows().iter().any(crate::Row::is_elsewhere));
        let mut target = assert_terminal_round_trips(&source, input.as_bytes());
        target.feed(b"\r\nlocal", Instant::now(), &mut Discard);
        assert!(!target.grid().rows().last().unwrap().is_elsewhere());
    }
}
