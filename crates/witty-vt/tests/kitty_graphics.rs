//! Kitty graphics protocol, direct transfers.
//! <https://sw.kovidgoyal.net/kitty/graphics-protocol/>
#[path = "support/common.rs"]
mod common;
use common::{feed, terminal};
use witty_vt::{Event, Terminal};

fn send(t: &mut Terminal, cmd: &str) -> String {
    let events = feed(t, format!("\x1b_G{cmd}\x1b\\").as_bytes());
    match &events[..] {
        [] => String::new(),
        [Event::Reply(reply)] => {
            let Some(body) = std::str::from_utf8(reply)
                .ok()
                .and_then(|v| v.strip_prefix("\x1b_G"))
                .and_then(|v| v.strip_suffix("\x1b\\"))
            else {
                panic!("incorrect framing {reply:?}");
            };
            body.into()
        }
        _ => panic!("unexpected reply {events:?}"),
    }
}

fn show(t: &mut Terminal, options: &str) -> String {
    send(t, &format!("a=T,f=24,s=1,v=1,c=1,r=1,C=1,{options};/wAA"))
}

#[test]
fn numbers_request_distinct_ids_and_refer_to_the_newest_survivor() {
    let mut t = terminal(8, 4);
    show(&mut t, "i=1");
    let first = show(&mut t, "I=20,p=2");
    let second = show(&mut t, "I=20,p=2");
    assert!(first.ends_with(",I=20,p=2;OK"));
    assert!(second.ends_with(",I=20,p=2;OK"));
    assert_ne!(first, second);
    assert_eq!(t.visible_images().placements.len(), 3);
    assert_eq!(send(&mut t, "a=p,I=20,p=2,c=1,r=1"), second);
    assert_eq!(send(&mut t, "a=d,d=N,I=20"), "");
    assert_eq!(send(&mut t, "a=p,I=20,p=2,c=1,r=1"), first);
    send(&mut t, "a=d,d=n,I=20,p=2");
    assert_eq!(t.visible_images().placements.len(), 1);
    assert_eq!(send(&mut t, "a=p,I=20,p=2,c=1,r=1"), first);
    send(&mut t, "a=d,d=N,I=20");
    assert!(send(&mut t, "a=p,I=20,p=2,c=1,r=1").contains(";ENOENT:"));
}

#[test]
fn ids_are_exclusive_even_for_delete_and_quiet_errors() {
    let mut t = terminal(8, 4);
    show(&mut t, "i=1");
    assert!(send(&mut t, "a=d,d=i,i=1,I=2").starts_with("i=1,I=2;EINVAL:"));
    assert_eq!(t.visible_images().placements.len(), 1);
    assert_eq!(show(&mut t, "i=1,I=2,q=2"), "");
    assert!(show(&mut t, "i=1,I=2,q=1").starts_with("i=1,I=2;EINVAL:"));
}

#[test]
fn capability_probes_leave_uploads_and_images_unchanged() {
    let mut t = terminal(8, 4);
    send(&mut t, "a=T,i=100,f=24,s=2,v=1,c=2,r=1,m=1;/wAA");
    assert_eq!(
        send(&mut t, "a=q,i=31,e=T,C=1,U=1,t=f;ignored"),
        "i=31,e=T,C=1,U=1;OK"
    );
    assert_eq!(send(&mut t, "a=q,i=31,e=f,X=1"), "i=31,e=f,X=1;OK");
    assert_eq!(send(&mut t, "a=q,i=31,e=d,d=R"), "i=31,e=d,d=R;OK");
    assert_eq!(send(&mut t, "m=0;AP8A"), "i=100;OK");
    assert_eq!(t.visible_images().sources.len(), 1);
    assert_eq!(show(&mut t, "i=31,N=1"), "i=31;OK");
}

#[test]
fn deletes_select_cells_cursor_rows_columns_z_and_inclusive_id_ranges() {
    for selector in [
        "c",
        "p,x=3,y=2",
        "q,x=3,y=2,z=-5",
        "x,x=3",
        "y,y=2",
        "z,z=-5",
        "r,x=2,y=2",
    ] {
        let mut t = terminal(8, 4);
        show(&mut t, "i=1");
        feed(&mut t, b"\x1b[1;2H");
        show(&mut t, "i=2,c=2,r=2,z=-5");
        feed(&mut t, b"\x1b[2;3H");
        send(&mut t, "a=d,d=q,x=3,y=2,z=4");
        assert_eq!(t.visible_images().placements.len(), 2);
        send(&mut t, &format!("a=d,d={selector}"));
        assert_eq!(t.visible_images().placements.len(), 1, "{selector}");
        assert_eq!(t.visible_images().placements[0].z, 0);
        send(&mut t, "a=p,i=2,c=1,r=1,C=1,z=-5");
        let (letter, options) = selector.split_at(1);
        send(
            &mut t,
            &format!("a=d,d={}{}", letter.to_ascii_uppercase(), options),
        );
        assert!(
            send(&mut t, "a=p,i=2,c=1,r=1").contains(";ENOENT:"),
            "{selector}"
        );
    }
}

#[test]
fn stack_order_is_z_then_client_id_even_when_upload_order_differs() {
    let mut t = terminal(8, 4);
    for options in ["i=20", "i=10", "i=30,z=-1"] {
        show(&mut t, options);
    }
    let s = t.visible_images();
    assert_eq!(
        s.placements.iter().map(|p| p.source).collect::<Vec<_>>(),
        [3, 2, 1]
    );
}

#[test]
fn children_follow_replacement_then_expire_with_parent() {
    let mut t = terminal(12, 6);
    show(&mut t, "i=1,p=2");
    feed(&mut t, b"\x1b[2;1H");
    assert_eq!(show(&mut t, "i=3,p=4,P=1,Q=2,H=2,V=1,C=0"), "i=3,p=4;OK");
    assert_eq!(t.cursor().col, 0);
    assert_eq!(show(&mut t, "i=5,p=6,P=3,Q=4,H=-1,V=-1"), "i=5,p=6;OK");
    send(&mut t, "a=p,i=1,p=2,c=1,r=1");
    let images = t.visible_images();
    assert_eq!(
        images
            .placements
            .iter()
            .map(|p| (p.row, p.col))
            .collect::<Vec<_>>(),
        [(1, 0), (2, 2), (1, 1)]
    );
    assert!(send(&mut t, "a=p,i=1,p=2,P=5,Q=6,c=1,r=1").contains(";ECYCLE:"));
    assert_eq!(t.visible_images(), images);
    send(&mut t, "a=d,d=i,i=1");
    assert_eq!(t.visible_images().placements, []);
    for id in [3, 5] {
        assert!(send(&mut t, &format!("a=p,i={id},c=1,r=1")).contains(";ENOENT:"));
    }
    assert_eq!(send(&mut t, "a=p,i=1,c=1,r=1"), "i=1;OK");
}

#[test]
fn relative_parents_are_screen_local_and_depth_is_bounded() {
    let mut t = terminal(8, 4);
    show(&mut t, "i=1,p=1");
    assert!(show(&mut t, "i=2,p=1,P=1,Q=2").contains(";ENOPARENT:"));
    assert!(show(&mut t, "i=2,p=1,P=1,Q=1,U=1").contains(";EINVAL:"));
    feed(&mut t, b"\x1b[?1049h");
    assert!(show(&mut t, "i=2,p=1,P=1,Q=1").contains(";ENOPARENT:"));
    feed(&mut t, b"\x1b[?1049l");
    for id in 2..=9 {
        assert_eq!(
            show(&mut t, &format!("i={id},p=1,P={},Q=1", id - 1)),
            format!("i={id},p=1;OK")
        );
    }
    assert!(show(&mut t, "i=10,p=1,P=9,Q=1").contains(";ETOODEEP:"));
    assert!(show(&mut t, "i=1,p=1,P=2,Q=1").contains(";ECYCLE:"));
    assert_eq!(t.visible_images().placements.len(), 9);
    show(&mut t, "i=1,p=1");
    assert_eq!(t.visible_images().placements.len(), 1);
}

#[test]
fn virtual_placeholders_anchor_relative_children_and_erase_independently() {
    let mut t = terminal(8, 5);
    t.set_cell_pixels(8, 8);
    show(&mut t, "i=42,p=1,U=1");
    assert_eq!(show(&mut t, "i=2,p=3,P=42,Q=1,H=1,V=1"), "i=2,p=3;OK");
    assert_eq!(t.visible_images().placements, []);
    feed(
        &mut t,
        "\x1b[38;5;42m\x1b[3;2H\u{10eeee}\x1b[1;5H\u{10eeee}".as_bytes(),
    );
    let p = t.visible_images().placements[0];
    assert_eq!((p.col, p.row), (2, 1));
    feed(&mut t, b"\x1b[1;5H ");
    let p = t.visible_images().placements[0];
    assert_eq!((p.col, p.row), (2, 3));
    send(&mut t, "a=d,d=R,x=42,y=42");
    assert_eq!(t.visible_images().placements, []);
}

#[test]
fn overwrites_crop_only_the_erased_cells_and_preserve_negative_backgrounds() {
    let mut t = terminal(8, 4);
    t.set_cell_pixels(1, 1);
    send(&mut t, "a=T,i=5,p=42,s=3,v=1,f=24,C=1;/wAAAP8AAAD/");
    feed(&mut t, b"\x1b[2Gx");
    let images = t.visible_images();
    assert_eq!(images.placements.len(), 2);
    assert_eq!(images.placements[0].crop, Some([0, 0, 1, 1]));
    assert_eq!(images.placements[1].crop, Some([2, 0, 1, 1]));
    assert_eq!(images.placements[1].col, 2);
    send(&mut t, "a=d,d=c");
    assert_eq!(t.visible_images().placements, []);
    show(&mut t, "i=1,z=-1");
    feed(&mut t, b"x");
    assert_eq!(t.visible_images().placements.len(), 1);
    feed(&mut t, b"\x1b[2K");
    assert_eq!(t.visible_images().placements, []);
}

#[test]
fn indexed_and_alpha_indexed_are_palette_independent_and_validate_lengths() {
    use witty_vt::ImageFormat;
    let mut t = terminal(8, 4);
    for (format, encoding, payload, bytes) in [
        (8, ImageFormat::Indexed, "APj/", &[0, 248, 255][..]),
        (
            16,
            ImageFormat::IndexedAlpha,
            "AP/4gP8A",
            &[0, 255, 248, 128, 255, 0][..],
        ),
    ] {
        assert_eq!(
            send(&mut t, &format!("a=q,i=31,e=T,f={format}")),
            format!("i=31,e=T,f={format};OK")
        );
        assert_eq!(
            send(&mut t, &format!("a=q,i=31,s=3,v=1,f={format};{payload}")),
            "i=31;OK"
        );
        assert_eq!(t.visible_images().sources, []);
        assert_eq!(
            send(
                &mut t,
                &format!("a=T,i=31,s=3,v=1,f={format},c=3,r=1;{payload}")
            ),
            "i=31;OK"
        );
        let src = &t.visible_images().sources[0];
        assert_eq!(src.format, encoding);
        assert_eq!(&*src.data, bytes);
        assert!(send(&mut t, &format!("i=31,s=2,v=1,f={format};{payload}")).contains(";EINVAL:"));
        assert_eq!(t.visible_images().sources[0], *src);
        send(&mut t, "a=d,d=I,i=31");
    }
}

#[test]
fn omitted_parent_placement_selects_one_stable_parent() {
    let mut t = terminal(8, 4);
    show(&mut t, "i=1,p=9");
    assert_eq!(show(&mut t, "i=2,p=2,P=1,H=1"), "i=2,p=2;OK");
    send(&mut t, "a=d,d=i,i=1");
    show(&mut t, "i=1");
    feed(&mut t, b"\x1b[2;4H");
    send(&mut t, "a=p,i=1,c=1,r=1");
    assert_eq!(show(&mut t, "i=2,p=2,P=1,H=1"), "i=2,p=2;OK");
    assert_eq!(t.visible_images().placements[2].col, 1);
    send(&mut t, "a=d,d=p,x=1,y=1");
    assert_eq!(t.visible_images().placements.len(), 1);
}

#[test]
fn compressed_png_retains_size_and_zlib_bytes_but_geometry_comes_from_ihdr() {
    const ZLIB: &str = "eJzrDPBz5+WS4mJgYOD19HAJYmBgYARhDiYGBoYJ5cH3GBgYeDxdHEM4rif/OH+AgYGZkZFB4m7vBgYGBgZPVz+XdU4JTQC37g9C";
    let mut t = terminal(8, 4);
    t.set_cell_pixels(8, 16);
    for bad in ["", ",S=12", ",S=16777217"] {
        assert!(send(&mut t, &format!("a=T,i=6,f=100,o=z{bad};{ZLIB}")).contains(";E"));
    }
    assert_eq!(
        send(&mut t, "a=q,i=6,e=T,f=100,o=z"),
        "i=6,e=T,f=100,o=z;OK"
    );
    assert_eq!(
        send(&mut t, &format!("a=T,i=6,f=100,o=z,S=69;{ZLIB}")),
        "i=6;OK"
    );
    let shown = t.visible_images();
    assert_eq!(shown.placements[0].dest_px, Some([1, 1]));
    let source = &shown.sources[0];
    assert!(source.compressed);
    assert_eq!(source.format, witty_vt::ImageFormat::Png);
    assert_eq!(&source.data[..6], &[0, 0, 0, 69, 0x78, 0x9c]);
    assert!(send(&mut t, "a=T,i=6,f=100,o=z,S=69;AAAA").contains(";EINVAL:"));
    assert_eq!(t.visible_images(), shown);
}

#[test]
fn erase_is_a_cell_mask_including_relative_images_and_explicit_z_below_text() {
    let mut t = terminal(9, 5);
    t.set_cell_pixels(1, 1);
    show(&mut t, "i=1,p=1,c=3,r=3");
    show(&mut t, "i=2,p=1,c=3,r=3,P=1,Q=1,H=4");
    feed(&mut t, b"\x1b[2;2H*\x1b[2;6H*");
    let before = t.visible_images();
    assert_eq!(before.placements.len(), 8);
    assert_eq!(
        before
            .placements
            .iter()
            .map(|p| p.cols * p.rows)
            .sum::<u16>(),
        16
    );
    send(&mut t, "a=d,d=p,x=6,y=2");
    assert_eq!(t.visible_images(), before);
    feed(&mut t, b"\x1b[2;1H\x1b[2K");
    assert_eq!(
        t.visible_images()
            .placements
            .iter()
            .map(|p| p.cols * p.rows)
            .sum::<u16>(),
        12
    );
    send(&mut t, "a=d,d=c");
    assert_eq!(t.visible_images().sources.len(), 2);
    send(&mut t, "a=d,d=p,x=1,y=1");
    assert_eq!(t.visible_images().placements, []);
}

#[test]
fn explicit_offsets_affect_the_inferred_dimension_and_are_bounded() {
    let mut t = terminal(8, 8);
    t.set_cell_pixels(8, 8);
    send(&mut t, "a=T,f=24,s=1,v=1,i=1,c=2,X=7,Y=1;/wAA");
    let p = t.visible_images().placements[0];
    assert_eq!(
        (p.cols, p.rows, p.dest_px, p.offset),
        (2, 2, Some([9, 9]), [7, 1])
    );
    send(&mut t, "a=p,i=1,r=2,Y=7,X=1");
    let p = t.visible_images().placements[1];
    assert_eq!(
        (p.cols, p.rows, p.dest_px, p.offset),
        (2, 2, Some([9, 9]), [1, 7])
    );
    assert!(send(&mut t, "a=p,i=1,X=8").contains(";EINVAL:"));
}

#[test]
fn pressure_from_cell_holes_retires_only_the_fragmented_placement() {
    let mut t = terminal(160, 3);
    show(&mut t, "i=2,c=160,r=1");
    feed(&mut t, b"\x1b[2;1H");
    show(&mut t, "i=3");
    for col in 1..70 {
        feed(&mut t, format!("\x1b[1;{}Hx", 2 * col).as_bytes());
    }
    assert_eq!(t.visible_images().placements.len(), 1);
    assert_eq!(t.visible_images().placements[0].row, 1);
    assert_eq!(send(&mut t, "a=p,i=2,c=1,r=1"), "i=2;OK");
}

#[test]
fn expired_parents_release_children_even_when_the_same_action_also_erases_them() {
    for op in ["\x1b_Ga=d,d=a\x1b\\", "\x1b[2J", "xx", "\n\n"] {
        let mut t = common::terminal_with_scrollback(8, 2, 0);
        show(&mut t, "i=1,p=1");
        show(&mut t, "i=2,p=2,P=1,Q=1,H=1");
        feed(&mut t, op.as_bytes());
        assert_eq!(t.visible_images().placements, [], "{op:?}");
        assert!(
            send(&mut t, "a=p,i=2,c=1,r=1").contains("ENOENT:"),
            "{op:?}"
        );
        assert_eq!(send(&mut t, "a=p,i=1,c=1,r=1"), "i=1;OK");
    }
}

#[test]
fn replacing_one_child_and_deleting_its_parent_preserves_independent_placements() {
    let mut t = terminal(8, 4);
    show(&mut t, "i=1,p=1");
    show(&mut t, "i=2,p=2,P=1,Q=1,H=1");
    send(&mut t, "a=p,i=2,p=3,c=1,r=1");
    send(&mut t, "a=d,d=I,i=1");
    assert_eq!(t.visible_images().placements.len(), 1);
    assert_eq!(send(&mut t, "a=p,i=2,p=3,c=1,r=1"), "i=2,p=3;OK");
    assert_eq!(t.visible_images().placements.len(), 1);
}

#[test]
fn deletes_do_not_reach_other_screens_or_unrelated_transmissions() {
    let mut t = terminal(8, 4);
    show(&mut t, "i=1");
    send(&mut t, "i=11,f=24,s=1,v=1;/wAA");
    feed(&mut t, b"\x1b[?1049h");
    show(&mut t, "i=1");
    send(&mut t, "a=d,d=R,x=1,y=4294967295");
    assert_eq!(t.visible_images().placements, []);
    feed(&mut t, b"\x1b[?1049l");
    assert_eq!(t.visible_images().placements.len(), 1);
    send(&mut t, "a=d,d=A");
    assert_eq!(send(&mut t, "a=p,i=11,c=1,r=1"), "i=11;OK");
}

#[test]
fn signed_offsets_clip_to_the_view_without_wrapping() {
    let mut t = terminal(8, 4);
    show(&mut t, "i=1,p=1");
    show(&mut t, "i=2,p=2,P=1,Q=1,H=2147483647,V=-2147483648");
    show(&mut t, "i=3,p=3,P=2,Q=2,H=-2147483648,V=2147483647,c=2,r=2");
    let images = t.visible_images();
    assert_eq!(images.placements.len(), 2);
    assert_eq!(
        (images.placements[1].row, images.placements[1].col),
        (-1, -1)
    );
}

#[test]
fn oversized_probe_fields_do_not_abort_the_current_transfer() {
    let mut t = terminal(8, 4);
    send(&mut t, "a=T,i=100,f=24,s=2,v=1,c=2,r=1,m=1;/wAA");
    let reply = send(&mut t, "a=q,i=31,e=T,c=65536,C=1,s=4097");
    assert_eq!(send(&mut t, "m=0;AP8A"), "i=100;OK");
    assert_eq!(reply, "i=31,e=T,C=1;OK");
}

#[test]
fn probes_can_report_normal_queries_and_the_compressed_source_length() {
    let mut t = terminal(8, 4);
    assert_eq!(send(&mut t, "a=q,i=31,e=q,f=24"), "i=31,e=q,f=24;OK");
    assert_eq!(
        send(&mut t, "a=q,i=31,e=T,f=100,o=z,S=69"),
        "i=31,e=T,f=100,S=69,o=z;OK"
    );
}

#[test]
fn numbered_upload_cannot_replace_an_image_on_another_screen() {
    let mut t = terminal(8, 4);
    show(&mut t, "i=1");
    let id = t.visible_images().placements[0].source;
    feed(&mut t, b"\x1b[?1049h");
    send(&mut t, "a=T,I=7,m=1,s=2,v=1,f=24,c=2,r=1;/wAA");
    feed(&mut t, b"\x1b[?1049l");
    send(&mut t, "m=0;AP8A");
    let images = t.visible_images();
    assert_eq!(images.placements.len(), 1);
    assert_eq!(images.placements[0].source, id);
}

#[test]
fn layer_delete_removes_hidden_children_only_on_the_active_screen() {
    let mut t = terminal(8, 4);
    t.set_cell_pixels(8, 8);
    for screen in [b"\x1b[?47l", b"\x1b[?47h"] {
        feed(&mut t, screen);
        show(&mut t, "i=42,p=1,U=1");
        show(&mut t, "i=2,p=1,P=42,Q=1,H=1,z=5");
    }
    send(&mut t, "a=d,d=Z,z=5");
    for (screen, expected) in [("\x1b[?47h", 0), ("\x1b[?47l", 1)] {
        feed(
            &mut t,
            format!("{screen}\x1b[38;5;42m\u{10eeee}").as_bytes(),
        );
        let images = t.visible_images();
        assert!(images.placements.iter().any(|p| p.z == 0));
        assert_eq!(
            images.placements.iter().filter(|p| p.z == 5).count(),
            expected
        );
    }
}

#[path = "kitty_graphics/animation.rs"]
mod animation;
