//! Direct images live in the active terminal, independent of its windows.
#[path = "support/common.rs"]
mod common;

use common::{feed, terminal, terminal_with_scrollback};
use witty_vt::{Event, ImageFormat};

const SHOW: &[u8] = b"\x1b_Ga=T,i=32,p=2,t=d,f=24,s=1,v=1,c=1,r=1,C=1;/wAA\x1b\\";

#[test]
fn direct_kitty_display_is_atomic_across_every_split() {
    for split in 0..=SHOW.len() {
        let mut t = terminal(6, 3);
        feed(&mut t, b"\x1b[2;3H");
        let mut events = feed(&mut t, &SHOW[..split]);
        events.extend(feed(&mut t, &SHOW[split..]));
        assert_eq!(events, [Event::Reply(b"\x1b_Gi=32,p=2;OK\x1b\\".to_vec())]);
        let images = t.visible_images();
        assert_eq!(images.sources.len(), 1);
        let src = &images.sources[0];
        assert_eq!(src.format, ImageFormat::Rgb);
        assert_eq!(src.data.as_ref(), [255, 0, 0]);
        let p = images.placements[0];
        assert_eq!(p.source, src.id);
        assert_eq!((p.row, p.col, p.cols, p.rows), (1, 2, 1, 1));
        assert_eq!((t.cursor().row, t.cursor().col), (1, 2));
    }
}

#[test]
fn transmit_chunks_put_replace_delete_and_reset() {
    let mut t = terminal(10, 5);
    t.set_cell_pixels(1, 1);
    assert_eq!(feed(&mut t, b"\x1b_Gi=1,f=24,s=2,v=1,m=1;/wAA\x1b\\"), []);
    assert_eq!(
        feed(&mut t, b"\x1b_Gm=0;AP8A\x1b\\"),
        [Event::Reply(b"\x1b_Gi=1;OK\x1b\\".to_vec())]
    );
    assert_eq!(t.visible_images().sources, []);
    feed(&mut t, b"\x1b_Ga=p,i=1,p=3\x1b\\\x1b_Ga=p,i=1,p=4\x1b\\");
    let old = t.visible_images();
    assert_eq!((old.sources.len(), old.placements.len()), (1, 2));
    assert_eq!(old.sources[0].data.as_ref(), [255, 0, 0, 0, 255, 0]);
    assert_eq!(old.placements[0].dest_px, Some([2, 1]));
    assert_eq!(t.cursor().col, 4);
    feed(&mut t, b"\x1b_Ga=d,d=i,i=1,p=3\x1b\\");
    assert_eq!(t.visible_images().placements.len(), 1);
    feed(&mut t, b"\x1b_Ga=T,i=1,s=1,v=1;AAAA/w==\x1b\\");
    let new = t.visible_images();
    assert_eq!(new.placements.len(), 1);
    assert_ne!(old.sources[0].id, new.sources[0].id);
    feed(&mut t, b"\x1b_Ga=d,d=A\x1b\\");
    assert_eq!(t.visible_images().sources, []);
    feed(&mut t, SHOW);
    let before = t.visible_images();
    feed(&mut t, b"\x1bc");
    assert_eq!(t.visible_images().sources, []);
    feed(&mut t, SHOW);
    assert_ne!(before.sources[0].id, t.visible_images().sources[0].id);
}

#[test]
fn placement_follows_scrolling_and_is_absent_from_upgrade() {
    let mut t = terminal_with_scrollback(6, 2, 2);
    feed(&mut t, SHOW);
    let mut after = terminal(6, 2);
    feed(&mut after, &t.state_as_vt());
    assert_eq!(after.visible_images().sources, []);
    feed(&mut t, b"\x1b[?1049h");
    assert_eq!(t.visible_images().sources, []);
    feed(&mut t, b"\x1b[?1049l");
    assert_eq!(t.visible_images().sources.len(), 1);
    feed(&mut t, b"\n\n");
    assert_eq!(t.visible_images().sources, []);
    t.scroll_viewport(1);
    assert_eq!(t.visible_images().placements[0].row, 0);
    feed(&mut t, b"\n\n");
    assert_eq!(t.visible_images().sources, []);
}

#[test]
fn bad_lengths_unsupported_media_and_quiet_errors_leave_display_unchanged() {
    let mut t = terminal(8, 4);
    feed(&mut t, SHOW);
    let original = t.visible_images();
    for invalid in [
        "f=24,s=4097,v=1",
        "t=f",
        "t=t",
        "t=s",
        "f=24,s=2,v=2",
        "f=100",
        "a=f",
        "o=x",
    ] {
        let msg = format!("\x1b_Gi=32,q=1,{invalid};AAAA\x1b\\");
        assert!(
            matches!(feed(&mut t,msg.as_bytes()).as_slice(), [Event::Reply(e)] if e.starts_with(b"\x1b_Gi=32;E"))
        );
        assert_eq!(t.visible_images(), original);
    }
    assert_eq!(feed(&mut t, b"\x1b_Ga=q,i=32,q=2,t=s;AAAA\x1b\\"), []);
}

const SIXEL: &[u8] = b"\x1bP0;1;0q\"1;1;1;6#1;2;100;0;0#1~\x1b\\";

#[test]
fn sixel_position_scrolling_and_cancellation() {
    let mut t = terminal(8, 4);
    t.set_cell_pixels(1, 3);
    feed(&mut t, b"\x1b[2;3H");
    assert_eq!(feed(&mut t, SIXEL), []);
    let shown = t.visible_images();
    let p = shown.placements[0];
    assert_eq!((p.row, p.col, p.cols, p.rows), (1, 2, 1, 2));
    assert_eq!(p.dest_px, Some([1, 6]));
    assert_eq!(shown.sources[0].format, ImageFormat::Sixel);
    assert_eq!(shown.sources[0].data.as_ref(), b"\"1;1;1;6#1;2;100;0;0#1~");
    assert_eq!((t.cursor().row, t.cursor().col), (2, 2));
    feed(&mut t, b"\x1bPq#1~\x18\x1bPq#1~\x1b[5n");
    assert_eq!(shown, t.visible_images());
    feed(&mut t, b"\x1b[?8452h\x1b[4;1H");
    feed(&mut t, SIXEL);
    assert_eq!((t.cursor().row, t.cursor().col), (3, 1));
    assert_eq!(t.visible_images().placements[1].row, 2);
    feed(&mut t, b"\x1b[?80h");
    feed(&mut t, SIXEL);
    assert_eq!((t.cursor().row, t.cursor().col), (3, 1));
    let fixed = t.visible_images().placements[2];
    assert_eq!((fixed.row, fixed.col), (0, 0));
}

#[test]
fn xtsmgraphics_distinguishes_limits_and_current_geometry() {
    let mut t = terminal(80, 24);
    t.set_cell_pixels(10, 20);
    let replies = feed(&mut t, b"\x1b[?1;1;0S\x1b[?2;1;0S\x1b[?2;4;0S");
    assert_eq!(
        replies,
        [
            Event::Reply(b"\x1b[?1;0;256S".to_vec()),
            Event::Reply(b"\x1b[?2;0;800;480S".to_vec()),
            Event::Reply(b"\x1b[?2;0;4096;4096S".to_vec()),
        ]
    );
}

#[test]
fn interrupted_image_never_crosses_server_upgrade() {
    for input in [SHOW, SIXEL] {
        let mut t = terminal(6, 2);
        t.set_cell_pixels(8, 16);
        feed(&mut t, &input[..input.len() - 2]);
        let mut next = terminal(6, 2);
        next.set_cell_pixels(8, 16);
        feed(&mut next, &t.state_as_vt());
        assert_eq!(feed(&mut next, b"\x1b\\ok"), []);
        assert_eq!(next.visible_images().placements, []);
        assert_eq!(common::screen_row_text(&next, 0), "ok");
    }
}

#[test]
fn visible_erase_preserves_history_and_alternate_clear_drops_named_sources() {
    let mut t = terminal_with_scrollback(6, 3, 5);
    feed(&mut t, SHOW);
    feed(&mut t, b"\x1b[?1049h");
    feed(&mut t, SHOW);
    feed(
        &mut t,
        b"\x1b[?1049l\x1b[?1049h\x1b_Ga=p,i=32,c=1,r=1\x1b\\",
    );
    assert_eq!(t.visible_images().placements, []);
    feed(&mut t, b"\x1b[?1049l");
    assert_eq!(t.visible_images().placements.len(), 1);
    feed(&mut t, b"\x1b[2J");
    assert_eq!(t.visible_images().placements, []);
    feed(&mut t, b"\x1b_Ga=p,i=32,c=1,r=1\x1b\\");
    assert_eq!(t.visible_images().placements.len(), 1);
    feed(&mut t, b"\x1b[1;1H\x1b[K");
    assert_eq!(t.visible_images().placements, []);
}

#[test]
fn canceled_middle_chunk_abandons_the_transfer() {
    let mut t = terminal(6, 3);
    feed(&mut t, b"\x1b_Ga=T,i=2,c=1,r=1,m=1,f=24,s=2,v=1;/wAA\x1b\\");
    feed(&mut t, b"\x1b_Gm=1;AAAA\x18");
    feed(&mut t, b"\x1b_Gm=0;AP8A\x1b\\");
    assert_eq!(t.visible_images().placements, []);
}

#[test]
fn independent_kitty_ids_and_illegal_interleaving() {
    let mut t = terminal(8, 4);
    // A transfer's continuation has no ID. A new header must never join a different transfer's bytes.
    feed(
        &mut t,
        b"\x1b_Ga=T,i=41,m=1,s=2,v=1,f=24,c=2,r=1;/wAA\x1b\\",
    );
    feed(&mut t, b"\x1b_Ga=T,i=42,s=1,v=1,f=24,c=1,r=1;AP8A\x1b\\");
    feed(&mut t, b"\x1b_Gm=0;AAAA\x1b\\");
    assert_eq!(t.visible_images().sources.len(), 1);
    feed(&mut t, b"\x1b_Ga=T,i=41,s=1,v=1,f=24,c=1,r=1;/wAA\x1b\\");
    feed(&mut t, b"\x1b_Ga=p,i=42,c=1,r=1\x1b\\");
    let both = t.visible_images();
    assert_eq!(both.sources.len(), 2);
    assert_eq!(both.placements.len(), 3);
    assert_eq!(both.placements[1].source, both.placements[2].source);
    assert_eq!(both.sources[0].data.as_ref(), [0, 255, 0]);
    assert_eq!(both.sources[1].data.as_ref(), [255, 0, 0]);
}

#[test]
fn virtual_kitty_placements_follow_their_placeholder_cells() {
    let mut t = terminal(8, 3);
    t.set_cell_pixels(8, 8);
    let result = feed(
        &mut t,
        b"\x1b_Ga=T,U=1,i=42,p=3,s=2,v=2,f=24,c=2,r=2;/wAAAP8AAAD/////\x1b\\",
    );
    assert_eq!(result, [Event::Reply(b"\x1b_Gi=42,p=3;OK\x1b\\".to_vec())]);
    assert_eq!(t.visible_images().placements, []);
    assert_eq!(t.cursor().col, 0);
    feed(
        &mut t,
        "\x1b[38;5;42;58;5;3m\u{10eeee}\u{305}\u{305}\u{10eeee}\r\n\u{10eeee}\u{30d}\u{10eeee}"
            .as_bytes(),
    );
    let shown = t.visible_images();
    assert_eq!(shown.sources.len(), 1);
    assert_eq!(shown.placements.len(), 1);
    let p = shown.placements[0];
    assert_eq!((p.row, p.col, p.rows, p.cols), (0, 0, 2, 2));
    feed(&mut t, b"\x1b[1;1HXX");
    let partial = t.visible_images();
    assert_eq!(partial.placements.len(), 1);
    assert_eq!(partial.placements[0].crop, Some([0, 1, 2, 1]));
    feed(&mut t, b"\x1b_Ga=d,d=a\x1b\\");
    assert_eq!(t.visible_images(), partial);
    feed(&mut t, b"\x1b_Ga=d,d=i,i=42,p=3\x1b\\");
    assert_eq!(t.visible_images().placements, []);
}

#[test]
fn oversized_image_strings_drain_without_leaking_text() {
    let mut t = terminal(8, 2);
    t.set_cell_pixels(8, 8);
    for (header, len) in [
        ("\x1b_Ga=T,i=1;", 8193),
        ("\x1bP0;1q", 16 * 1024 * 1024 + 1),
        ("\x1b]1337;File=inline=1:", 23 * 1024 * 1024),
    ] {
        feed(&mut t, b"\x1bc");
        feed(&mut t, header.as_bytes());
        let block = [b'~'; 8192];
        for _ in 0..(len / 8192) {
            feed(&mut t, &block);
        }
        feed(&mut t, &block[..len % 8192]);
        feed(&mut t, b"image-tail\x1b\\ok");
        assert_eq!(t.visible_images().placements, []);
        assert_eq!(common::screen_row_text(&t, 0), "ok");
        assert_eq!(t.cursor().row, 0);
    }
}

#[test]
fn sixel_color_registers_are_private_until_mode_1070_is_reset() {
    let mut t = terminal(8, 2);
    assert_eq!(
        feed(&mut t, b"\x1b[?1070$p\x1b[?1070l\x1b[?1070$p"),
        [
            Event::Reply(b"\x1b[?1070;1$y".to_vec()),
            Event::Reply(b"\x1b[?1070;2$y".to_vec()),
        ]
    );
}

#[test]
fn kitty_preserves_aspect_and_clamps_crop_to_the_source() {
    let mut t = terminal(10, 4);
    t.set_cell_pixels(8, 16);
    feed(
        &mut t,
        b"\x1b_Ga=T,i=1,f=24,s=2,v=1,c=4,r=2,x=1,w=5;/wAAAP8A\x1b\\",
    );
    let p = t.visible_images().placements[0];
    assert_eq!(p.crop, Some([1, 0, 1, 1]));
    assert_eq!(p.dest_px, Some([32, 32]));
    feed(&mut t, b"\x1b_Ga=p,i=1,c=2,r=2\x1b\\");
    let p = t.visible_images().placements[1];
    assert_eq!(p.dest_px, Some([16, 8]));
    assert_eq!(p.offset, [0, 12]);
    feed(&mut t, b"\x1b_Ga=p,i=1,c=2,r=2,X=8\x1b\\");
    assert_eq!(t.visible_images().placements.len(), 2);
}

#[test]
fn kitty_virtual_image_uses_the_high_id_byte_and_clips_letterboxing() {
    let mut t = terminal(5, 3);
    t.set_cell_pixels(8, 16);
    feed(
        &mut t,
        b"\x1b_Ga=t,i=33554474,f=24,s=1,v=1;/wAA\x1b\\\x1b_Ga=p,U=1,i=33554474,c=2,r=2\x1b\\",
    );
    feed(
        &mut t,
        "\x1b[38;2;0;0;42m\u{10eeee}\u{305}\u{305}\u{30e}\u{10eeee}".as_bytes(),
    );
    let p = t.visible_images().placements[0];
    assert_eq!((p.cols, p.rows), (2, 1));
    assert_eq!(p.dest_px, Some([16, 8]));
    assert_eq!(p.offset, [0, 8]);
}

#[test]
fn printing_over_a_placement_removes_it_without_forgetting_named_pixels() {
    for text in ["xxx", "x界", "  λ"] {
        let mut t = terminal(8, 4);
        feed(&mut t, b"\x1b[2;3H");
        feed(&mut t, SHOW);
        feed(&mut t, b"\x1b[3;1Hsafe\x1b[2;1H");
        assert_eq!(t.visible_images().placements.len(), 1);
        feed(&mut t, text.as_bytes());
        assert_eq!(t.visible_images().placements, [], "{text}");
        feed(&mut t, b"\x1b_Ga=p,i=32,c=1,r=1,C=1\x1b\\");
        assert_eq!(t.visible_images().placements.len(), 1);
    }
}

#[test]
fn an_ascii_run_erases_a_picture_only_after_wrapping_into_its_cells() {
    let mut t = terminal(6, 4);
    feed(&mut t, b"\x1b[2;1H");
    feed(&mut t, SHOW);
    feed(&mut t, b"\x1b[H123456");
    assert_eq!(t.visible_images().placements.len(), 1);
    feed(&mut t, b"7");
    assert_eq!(t.visible_images().placements, []);
}

#[test]
fn regions_move_placements_with_surviving_rows_and_release_the_departing_row() {
    for (op, expected) in [
        ("\x1b[S", 1),
        ("\x1b[T", 3),
        ("\x1b[L", 3),
        ("\x1b[M", 1),
        ("\x1bM", 3),
        ("\x1b[4;1H\n", 1),
        ("\x1b[4;8Hxy", 1),
    ] {
        let mut t = terminal(8, 6);
        feed(&mut t, b"\x1b[2;4r\x1b[3;4H");
        feed(&mut t, SHOW);
        feed(&mut t, b"\x1b[2;1H");
        feed(&mut t, op.as_bytes());
        assert_eq!(t.visible_images().placements[0].row, expected, "{op:?}");
        feed(&mut t, b"\x1b[3S");
        assert_eq!(t.visible_images().placements, []);
    }
}

#[test]
fn soft_wrap_above_an_image_preserves_its_physical_row() {
    let mut t = terminal(8, 6);
    feed(&mut t, b"\x1b[4;1H");
    feed(&mut t, SHOW);
    feed(&mut t, b"\x1b[H123456789");
    assert_eq!(t.visible_images().placements[0].row, 3);
}
