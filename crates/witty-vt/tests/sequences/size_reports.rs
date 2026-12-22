//! In-band size reports (mode 2048): `CSI 48 ; rows ; cols ; height ; width t`.

use witty_vt::{Config, DecMode, Event, ReplyKind, ReplyKinds, Size, Terminal};

use crate::support::{feed, reply, terminal, terminal_with};

/// A terminal of 80 x 24 cells of 9 x 17 pixels, with the mode on and its first report read.
fn subscribed() -> Terminal {
    let mut t = terminal(80, 24);
    t.set_cell_pixels(9, 17);
    assert_eq!(
        feed(&mut t, b"\x1b[?2048h"),
        [reply("\x1b[48;24;80;408;720t")]
    );
    t
}

fn text(report: Option<Vec<u8>>) -> Option<String> {
    report.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

#[test]
fn decrqm_reports_the_mode_off_on_and_off_again() {
    let mut t = terminal(80, 24);
    assert_eq!(feed(&mut t, b"\x1b[?2048$p"), [reply("\x1b[?2048;2$y")]);
    feed(&mut t, b"\x1b[?2048h");
    assert_eq!(feed(&mut t, b"\x1b[?2048$p"), [reply("\x1b[?2048;1$y")]);
    feed(&mut t, b"\x1b[?2048l");
    assert_eq!(feed(&mut t, b"\x1b[?2048$p"), [reply("\x1b[?2048;2$y")]);
}

#[test]
fn every_enable_reports_the_size_in_query_order() {
    let mut t = subscribed();
    assert_eq!(
        feed(&mut t, b"\x1b[5n\x1b[?2048h\x1b[5n"),
        [
            reply("\x1b[0n"),
            reply("\x1b[48;24;80;408;720t"),
            reply("\x1b[0n")
        ]
    );
}

#[test]
fn unknown_pixels_are_reported_as_zero_until_measured() {
    let mut t = terminal(80, 24);
    assert_eq!(feed(&mut t, b"\x1b[?2048h"), [reply("\x1b[48;24;80;0;0t")]);
    t.resize(Size::new(90, 30));
    assert_eq!(
        text(t.take_size_report()).as_deref(),
        Some("\x1b[48;30;90;0;0t")
    );
    t.set_cell_pixels(10, 20);
    assert_eq!(
        text(t.take_size_report()).as_deref(),
        Some("\x1b[48;30;90;600;900t")
    );
}

#[test]
fn a_resize_owes_one_report_of_the_latest_size() {
    let mut t = subscribed();
    assert_eq!(t.take_size_report(), None);
    t.resize(Size::new(100, 30));
    t.resize(Size::new(42, 10));
    assert_eq!(
        text(t.take_size_report()).as_deref(),
        Some("\x1b[48;10;42;170;378t")
    );
    assert_eq!(t.take_size_report(), None);
}

/// The way back reflowed or cut the text, so the program still has to draw again.
#[test]
fn a_resize_there_and_back_still_owes_a_report() {
    let mut t = subscribed();
    t.resize(Size::new(42, 10));
    t.resize(Size::new(80, 24));
    assert_eq!(
        text(t.take_size_report()).as_deref(),
        Some("\x1b[48;24;80;408;720t")
    );
}

#[test]
fn new_cell_dimensions_owe_a_report_without_a_new_cell_count() {
    let mut t = subscribed();
    t.set_cell_pixels(10, 20);
    t.resize(Size::new(80, 24));
    assert_eq!(
        text(t.take_size_report()).as_deref(),
        Some("\x1b[48;24;80;480;800t")
    );
}

#[test]
fn the_same_geometry_owes_nothing() {
    let mut t = subscribed();
    t.set_cell_pixels(9, 17);
    t.resize(Size::new(80, 24));
    assert_eq!(t.take_size_report(), None);
}

#[test]
fn only_a_subscriber_is_owed_a_report() {
    let mut t = terminal(80, 24);
    t.resize(Size::new(42, 10));
    t.request_size_report();
    assert_eq!(t.take_size_report(), None);
    // A resize before the program subscribed is in its first report.
    assert_eq!(feed(&mut t, b"\x1b[?2048h"), [reply("\x1b[48;10;42;0;0t")]);
    assert_eq!(t.take_size_report(), None);
    for off in [&b"\x1b[?2048l"[..], b"\x1bc"] {
        feed(&mut t, b"\x1b[?2048h");
        t.resize(Size::new(50, 11));
        feed(&mut t, off);
        assert!(!t.modes().dec(DecMode::SizeReports));
        assert_eq!(t.take_size_report(), None, "{off:?}");
        t.resize(Size::new(42, 10));
        assert_eq!(t.take_size_report(), None, "{off:?}");
    }
}

/// The report an enable gives has the new size, so none follows it.
#[test]
fn an_enable_after_a_resize_settles_what_was_owed() {
    let mut t = subscribed();
    t.resize(Size::new(42, 10));
    assert_eq!(
        feed(&mut t, b"\x1b[?2048h"),
        [reply("\x1b[48;10;42;170;378t")]
    );
    assert_eq!(t.take_size_report(), None);
}

#[test]
fn a_requested_report_repeats_the_size() {
    let mut t = subscribed();
    t.request_size_report();
    assert_eq!(
        text(t.take_size_report()).as_deref(),
        Some("\x1b[48;24;80;408;720t")
    );
    assert_eq!(t.take_size_report(), None);
}

#[test]
fn size_reports_honor_the_reply_policy() {
    let mut config = Config::new(Size::new(80, 24));
    config.replies = ReplyKinds::V1_DEFAULT.without(ReplyKind::TextAreaSize);
    let mut t = terminal_with(config);
    assert_eq!(feed(&mut t, b"\x1b[?2048h"), Vec::<Event>::new());
    t.resize(Size::new(42, 10));
    assert_eq!(t.take_size_report(), None);
}
