//! OSC 1337 inline images. The transport may split anywhere, even inside base64.
#[path = "support/common.rs"]
mod common;

use base64::{Engine, engine::general_purpose::STANDARD};
use common::{feed, screen_row_text, terminal};
use witty_vt::{Event, ImageFormat};

const RED: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVQI12P4z8AAAAMBAQAY3Y2wAAAAAElFTkSuQmCC";
const OPTIONS: &str = "inline=1;size=69;width=1;height=1;preserveAspectRatio=0";
const END: &[u8] = b"\x1b]1337;FileEnd\x07";

#[test]
fn direct_png_has_no_reply_and_advances_one_cell_across_every_split() {
    for terminator in ["\x07", "\x1b\\"] {
        let image = format!("\x1b]1337;File={OPTIONS}:{RED}{terminator}");
        for split in 0..=image.len() {
            let mut t = terminal(8, 4);
            feed(&mut t, b"\x1b[2;3H");
            assert_eq!(feed(&mut t, &image.as_bytes()[..split]), []);
            assert_eq!(feed(&mut t, &image.as_bytes()[split..]), []);
            let snapshot = t.visible_images();
            assert_eq!(snapshot.sources.len(), 1);
            assert_eq!(snapshot.sources[0].format, ImageFormat::Png);
            assert_eq!(
                snapshot.sources[0].data.as_ref(),
                STANDARD.decode(RED).unwrap()
            );
            let rect = snapshot.placements[0];
            assert_eq!((rect.row, rect.col, rect.cols, rect.rows), (1, 2, 1, 1));
            assert_eq!((t.cursor().row, t.cursor().col), (1, 3));
        }
    }
}

#[test]
fn multipart_waits_for_file_end_even_when_split_inside_a_quartet() {
    for split in 1..RED.len() {
        let mut t = terminal(8, 4);
        let parts = format!(
            "\x1b]1337;MultipartFile={OPTIONS}\x07\x1b]1337;FilePart={}\x1b\\\x1b]1337;FilePart={}\x07",
            &RED[..split],
            &RED[split..]
        );
        assert_eq!(feed(&mut t, parts.as_bytes()), []);
        assert_eq!(t.visible_images().sources, []);
        assert_eq!(feed(&mut t, END), []);
        assert_eq!(t.visible_images().sources.len(), 1);
        assert_eq!(t.cursor().col, 1);
    }
}

#[test]
fn malformed_or_cancelled_parts_discard_the_pending_transfer() {
    for (data, interruption) in [
        (RED, "\x1b]1337;FilePart=*\x07"),
        (RED, "\x1b]1337;FilePart=X\x18"),
        (RED, "\x1b]1337;FilePart=X\x1a"),
        (&RED[..40], "\x1b]1337;FileEnd\x07"),
        (RED, "\x1bc"),
    ] {
        let mut t = terminal(8, 4);
        let start = format!("\x1b]1337;MultipartFile={OPTIONS}\x07\x1b]1337;FilePart=");
        feed(&mut t, format!("{start}{data}\x07").as_bytes());
        feed(&mut t, interruption.as_bytes());
        feed(&mut t, END);
        assert!(t.visible_images().sources.is_empty(), "{interruption:?}");
        // SUB retains its ordinary control semantics, printing the substitute glyph.
        assert_eq!(t.cursor().col, u16::from(interruption.ends_with('\x1a')));
        feed(&mut t, format!("{start}{RED}\x07").as_bytes());
        feed(&mut t, END);
        assert_eq!(t.visible_images().sources.len(), 1);
    }
}

#[test]
fn downloads_conflicting_sizes_and_malformed_data_never_move_the_cursor() {
    let mut t = terminal(8, 4);
    t.set_cell_pixels(8, 16);
    for metadata in [
        "",
        "inline=0",
        "inline=1;inline=0",
        "inline=1;size=68",
        "inline=1;size=70",
        "inline=1;size=16777217",
        "inline=1;width=0",
        "inline=1;height=999999999999px",
        "inline=1;width=-1",
        "inline=1;width=3;width=4",
    ] {
        let frame = format!("\x1b]1337;File={metadata}:{RED}\x07");
        assert_eq!(feed(&mut t, frame.as_bytes()), []);
    }
    for data in ["!%^", "Zm9v", &RED[..40], &format!("{RED}*")] {
        feed(
            &mut t,
            format!("\x1b]1337;File=inline=1:{data}\x07").as_bytes(),
        );
    }
    assert_eq!(t.visible_images().sources, []);
    assert_eq!(t.cursor().col, 0);
    feed(
        &mut t,
        format!("\x1b]1337;File=inline=1;name=Li4vZm9v:{RED}\x07").as_bytes(),
    );
    assert_eq!(t.cursor().col, 1);
}

#[test]
fn pixel_percent_and_cell_units_fit_the_aspect_ratio_before_rounding() {
    for (args, expected) in [
        ("width=auto;height=auto", (1, 1)),
        ("width=32px", (4, 2)),
        ("height=2", (4, 2)),
        ("width=50%;height=25%", (6, 3)),
        ("width=50%;height=25%;preserveAspectRatio=0", (10, 3)),
        ("width=9px;height=100px", (2, 1)),
    ] {
        let mut t = terminal(20, 12);
        t.set_cell_pixels(8, 16);
        let frame = format!("\x1b]1337;File=inline=1;{args}:{RED}\x07");
        feed(&mut t, frame.as_bytes());
        let rect = t.visible_images().placements[0];
        assert_eq!((rect.cols, rect.rows), expected, "{args}");
        assert_eq!((t.cursor().col, t.cursor().row + 1), expected);
    }
}

#[test]
fn handoff_discards_unfinished_inline_payload_but_eats_its_tail() {
    let mut t = terminal(8, 4);
    let input = format!("\x1b]1337;File={OPTIONS}:{RED}");
    feed(&mut t, input.as_bytes());
    let checkpoint = t.state_as_vt();
    assert!(!checkpoint.windows(RED.len()).any(|w| w == RED.as_bytes()));
    let mut restored = terminal(8, 4);
    feed(&mut restored, &checkpoint);
    feed(&mut restored, b"tail\x07X");
    assert_eq!(restored.visible_images().sources, []);
    assert_eq!(screen_row_text(&restored, 0), "X");
}

#[test]
fn larger_inline_osc_preserves_the_adjacent_title() {
    let mut data = STANDARD.decode(RED).unwrap();
    let end = data.split_off(data.len() - 12);
    data.resize(1 << 20, 0);
    data.extend(end);
    let encoded = STANDARD.encode(data);
    let mut t = terminal(8, 4);
    t.set_cell_pixels(8, 16);
    // A full metadata block fits independently of the OSC framing.
    let args = "inline=1;name=";
    let name = "A".repeat(4096 - args.len());
    let frame = format!("\x1b]1337;File={args}{name}:{encoded}\x07\x1b]2;done\x07");
    assert_eq!(
        feed(&mut t, frame.as_bytes()),
        [Event::Title("done".into())]
    );
    assert_eq!(t.visible_images().sources.len(), 1);
}

#[test]
fn jpeg_header_determines_intrinsic_aspect_without_decoding_pixels() {
    // A red 8 by 4 JPEG from ImageMagick.
    let red = concat!(
        "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgICAgMCAgIDAwMDBAYEBAQEBAgGBgUGCQgKCgkICQkK",
        "DA8MCgsOCwkJDRENDg8QEBEQCgwSExIQEw8QEBD/2wBDAQMDAwQDBAgEBAgQCwkLEBAQEBAQEBAQEBAQ",
        "EBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBD/wAARCAAEAAgDAREAAhEBAxEB/8QA",
        "FAABAAAAAAAAAAAAAAAAAAAACP/EABQQAQAAAAAAAAAAAAAAAAAAAAD/xAAVAQEBAAAAAAAAAAAAAAAA",
        "AAAHCf/EABQRAQAAAAAAAAAAAAAAAAAAAAD/2gAMAwEAAhEDEQA/ADoDFU3/2Q==",
    );
    let mut t = terminal(20, 12);
    t.set_cell_pixels(8, 16);
    feed(
        &mut t,
        format!("\x1b]1337;File=inline=1;width=8:{red}\x07").as_bytes(),
    );
    let images = t.visible_images();
    let src = &images.sources[0];
    assert_eq!(
        (src.format, src.width, src.height),
        (ImageFormat::Jpeg, 8, 4)
    );
    let p = images.placements[0];
    assert_eq!((p.cols, p.rows), (8, 2));
}

#[test]
fn native_and_pixel_sizes_are_not_stretched_to_the_last_cell_boundary() {
    for (args, pixels) in [
        ("width=auto", Some([1, 1])),
        ("width=17px", Some([17, 17])),
        ("height=23px;width=100px", Some([23, 23])),
        (
            "height=23px;width=100px;preserveAspectRatio=0",
            Some([100, 23]),
        ),
        ("width=2;height=2;preserveAspectRatio=0", None),
    ] {
        let mut t = terminal(20, 12);
        t.set_cell_pixels(8, 16);
        feed(
            &mut t,
            format!("\x1b]1337;File=inline=1;{args}:{RED}\x07").as_bytes(),
        );
        assert_eq!(t.visible_images().placements[0].dest_px, pixels);
    }
}

#[test]
fn inline_type_hints_cannot_enable_downloads_or_override_the_raster() {
    for (args, count) in [
        ("inline=1;type=image/png;mode=regular", 1),
        ("inline=1;type=png", 1),
        ("type=image/png", 0),
        ("inline=0;type=png", 0),
        ("inline=1;type=image/jpeg", 0),
        ("inline=1;type=text/plain", 0),
        ("inline=1;type=png;type=png", 0),
    ] {
        let mut t = terminal(8, 4);
        t.set_cell_pixels(8, 16);
        let image = format!("\x1b]1337;File={args}:{RED}\x07");
        assert_eq!(feed(&mut t, image.as_bytes()), []);
        assert_eq!(t.visible_images().sources.len(), count, "{args}");
    }
}

#[test]
fn a_partial_cell_reserves_cursor_space_without_stretching_the_picture() {
    for (args, pixels, cells) in [
        ("width=1", [8, 8], (1, 1)),
        ("width=3;height=2;preserveAspectRatio=1", [24, 24], (3, 2)),
        ("width=10%", [12, 12], (2, 1)),
        ("height=10%;width=3;preserveAspectRatio=0", [24, 20], (3, 2)),
    ] {
        let mut t = terminal(15, 12);
        t.set_cell_pixels(8, 16);
        feed(
            &mut t,
            format!("\x1b]1337;File=inline=1;{args}:{RED}\x07").as_bytes(),
        );
        let p = t.visible_images().placements[0];
        assert_eq!((p.cols, p.rows), cells, "{args}");
        assert_eq!((t.cursor().col, t.cursor().row + 1), cells, "{args}");
        assert_eq!(p.dest_px, Some(pixels), "{args}");
    }
}
