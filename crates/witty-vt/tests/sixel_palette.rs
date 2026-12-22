//! Shared register changes affect later images, never already placed pixels.
#[path = "support/common.rs"]
mod common;
use common::{feed, terminal};

#[test]
fn shared_colors_are_captured_at_display_time_and_private_images_cannot_change_them() {
    let mut term = terminal(30, 15);
    term.set_cell_pixels(8, 16);
    feed(&mut term, b"\x1b[?1070l\x1bPq#5;2;100;0;0~\x1b\\");
    feed(&mut term, b"\x1b[?1070h\x1bPq#5;2;0;100;0~\x1b\\");
    feed(&mut term, b"\x1b[?1070l\x1bPq#5~\x1b\\");
    let before = term.visible_images();
    assert_eq!(before.sources.len(), 3);
    assert_eq!(before.sources[1].data.as_ref(), b"#5;2;0;100;0~");
    assert_eq!(before.sources[2].data.as_ref(), b"#5;2;100;0;0#3#5~");
    feed(&mut term, b"\x1bPq#5;1;120;30;50~\x1b\\\x1bPq#5~\x1b\\");
    let after = term.visible_images();
    assert_eq!(after.sources[2].data, before.sources[2].data);
    assert_eq!(after.sources[4].data.as_ref(), b"#5;1;120;30;50#3#5~");
}

#[test]
fn failed_or_cancelled_sixel_does_not_publish_a_partial_palette() {
    let mut term = terminal(30, 15);
    term.set_cell_pixels(8, 16);
    feed(&mut term, b"\x1b[?1070l\x1bPq#4;2;10;20;30!0~\x1b\\");
    feed(&mut term, b"\x1bPq#4;2;90;90;90~\x18\x1bPq#4~\x1b\\");
    assert_eq!(term.visible_images().sources[0].data.as_ref(), b"#4~");
}
