//! The server supplies the profile's resolved colors to each terminal.
use witty_term::{EventBatch, TermState, TerminalColors};

#[test]
fn theme_notifications_follow_a_subscribed_terminal_transition() {
    let mut state = TermState::new(10, 3, 0);
    let dark = TerminalColors {
        foreground: [0xda; 3],
        background: [0x1b, 0x1c, 0x1f],
        cursor: [0xda; 3],
        selection: [0x21, 0x35, 0x46],
        palette: [[0; 3]; 16],
        light: false,
    };
    let light = TerminalColors {
        light: true,
        ..dark
    };
    assert_eq!(state.set_colors(dark), None);
    state.feed(
        b"\x1b[?2031h",
        std::time::Instant::now(),
        &mut EventBatch::new(),
    );
    assert_eq!(state.set_colors(light), Some(b"\x1b[?997;2n".to_vec()));
    assert_eq!(state.set_colors(light), None);
    assert_eq!(state.set_colors(dark), Some(b"\x1b[?997;1n".to_vec()));
    state.feed(
        b"\x1b[?2031l",
        std::time::Instant::now(),
        &mut EventBatch::new(),
    );
    assert_eq!(state.set_colors(light), None);
}

#[test]
fn screen_colors_and_underline_attributes_survive_encoding() {
    use witty_protocol::{Color, RowBuilder, flags};
    use witty_term::{RawRows, encode_rows};
    let mut state = TermState::new(10, 3, 0);
    state.feed(
        b"\x1b]4;201;#012345\x07\x1b]11;#789abc\x07\x1b[?5h\x1b[4:3;58:2::255:12:19mW",
        std::time::Instant::now(),
        &mut EventBatch::new(),
    );
    let colors = state.screen_colors(None).expect("terminal overrides");
    assert_eq!(colors.background, Some([0x78, 0x9a, 0xbc]));
    assert_eq!(colors.indexed.as_slice(), &[(201, [1, 0x23, 0x45])]);
    assert!(colors.reverse);
    assert_eq!(state.screen_colors(Some(&colors)), None);
    let mut raw = RawRows::new();
    state.snapshot_rows(&[0], &mut raw);
    let mut out = Vec::new();
    encode_rows(&raw, &mut RowBuilder::new(), &mut out);
    let style = out[0].runs[0].style;
    assert_eq!(style.underline_color, Color::Rgb(255, 12, 19));
    assert_eq!(style.flags & flags::UNDERLINE_KIND, flags::CURLY);
}
