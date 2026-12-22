//! Match sixel raster proportions and the register limits reported to the sender.
#[path = "support/common.rs"]
mod common;

use common::{feed, terminal};
use witty_vt::Event;

#[test]
fn sixel_aspect_scales_the_destination_and_cursor_but_not_the_decoded_pixels() {
    for (body, height) in [
        ("q~", 12),
        ("2q~", 30),
        ("3q~", 18),
        ("7q~", 6),
        ("2q\"3;2;1;6~", 12),
        ("2q\"1;1;1;6~", 6),
    ] {
        let mut t = terminal(10, 12);
        t.set_cell_pixels(2, 3);
        feed(&mut t, format!("\x1bP{body}\x1b\\").as_bytes());
        let shown = t.visible_images();
        assert_eq!(shown.sources[0].height, 6);
        assert_eq!(shown.placements[0].dest_px, Some([1, height]), "{body}");
        assert_eq!(u32::from(t.cursor().row), height / 3 - 1);
    }
}

#[test]
fn changing_the_number_of_registers_limits_color_selection_until_reset() {
    let mut t = terminal(10, 6);
    t.set_cell_pixels(8, 16);
    let replies = feed(&mut t, b"\x1b[?1;3;16S\x1b[?1;1S\x1b[?1;4S\x1b[?1;3;257S");
    let reply = |s: &str| Event::Reply(format!("\x1b[?1;{s}S").into_bytes());
    assert_eq!(
        replies,
        [reply("0;16"), reply("0;16"), reply("0;256"), reply("3")]
    );
    feed(&mut t, b"\x1bPq#16~\x1b\\");
    assert_eq!(t.visible_images().sources, []);
    assert_eq!(feed(&mut t, b"\x1b[?1;2S"), [reply("0;256")]);
    feed(&mut t, b"\x1bPq#16~\x1b\\");
    assert_eq!(t.visible_images().sources.len(), 1);
    assert_eq!(
        feed(&mut t, b"\x1b[?2;3;10;10S"),
        [Event::Reply(b"\x1b[?2;3S".to_vec())]
    );
}
