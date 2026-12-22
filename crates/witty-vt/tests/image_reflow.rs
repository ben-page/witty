//! Ordinary placements follow surviving text when the grid changes shape.
#[path = "support/common.rs"]
mod common;

use common::{feed, terminal};
use witty_vt::Size;

const SHOW: &[u8] = b"\x1b_Ga=T,i=32,p=2,t=d,f=24,s=1,v=1,c=1,r=1,C=1;/wAA\x1b\\";

#[test]
fn breaking_a_wrap_above_the_image_keeps_its_row() {
    for erase in ["K", "1K", "2K", "X", "1J"] {
        let mut t = terminal(4, 5);
        feed(&mut t, b"abcde\x1b[3;2H");
        feed(&mut t, SHOW);
        feed(&mut t, format!("\x1b[1;4H\x1b[{erase}").as_bytes());
        let images = t.visible_images();
        assert_eq!(images.placements.len(), 1, "{erase}");
        let p = images.placements[0];
        assert_eq!((p.row, p.col), (2, 1), "{erase}");
        t.resize(Size::new(8, 5));
        let p = t.visible_images().placements[0];
        assert_eq!((p.row, p.col), (2, 1), "{erase}");
    }
}

#[test]
fn a_dropped_anchor_cannot_reappear_on_a_fresh_blank_row() {
    let mut t = terminal(4, 5);
    feed(&mut t, b"\x1b[5;2H");
    feed(&mut t, SHOW);
    feed(&mut t, b"\x1b[H");
    t.resize(Size::new(4, 2));
    assert_eq!(t.visible_images().placements, []);
    t.resize(Size::new(4, 5));
    assert_eq!(t.visible_images().placements, []);
}

#[test]
fn replacing_the_display_with_the_alignment_pattern_erases_placements() {
    let mut t = terminal(4, 5);
    feed(&mut t, SHOW);
    feed(&mut t, b"\x1b#8");
    assert_eq!(t.visible_images().placements, []);
}

#[test]
fn edits_in_a_narrow_window_do_not_pull_a_hidden_image_onto_the_right_edge() {
    for (edit, row) in [
        ("\x1b[1;1H\x1b[K", 2),
        ("\x1b[3;4Hx", 2),
        ("\x1b[3;4H\x1b_Ga=d,d=c\x1b\\", 2),
        ("\x1b[2;5r\x1b[S", 1),
        // The two rows of text above the image rejoin when the window widens.
        ("\x1b[Habcde", 1),
    ] {
        let mut t = terminal(8, 5);
        feed(&mut t, b"\x1b[3;7H");
        feed(&mut t, SHOW);
        feed(&mut t, b"\x1b[H");
        t.resize(Size::new(4, 5));
        assert_eq!(t.visible_images().placements, []);
        feed(&mut t, edit.as_bytes());
        assert_eq!(t.visible_images().placements, [], "{edit:?}");
        t.resize(Size::new(8, 5));
        let shown = t.visible_images();
        assert_eq!(shown.placements.len(), 1, "{edit:?}");
        let p = shown.placements[0];
        assert_eq!((p.row, p.col), (row, 6), "{edit:?}");
    }
}

#[test]
fn a_child_can_remain_visible_to_the_left_of_a_hidden_parent() {
    let mut t = terminal(8, 5);
    feed(&mut t, b"\x1b[3;7H");
    feed(&mut t, SHOW);
    feed(
        &mut t,
        b"\x1b_Ga=T,i=33,P=32,Q=2,H=-5,f=24,s=1,v=1,c=1,r=1;/wAA\x1b\\",
    );
    feed(&mut t, b"\x1b[H");
    t.resize(Size::new(4, 5));
    let images = t.visible_images();
    assert_eq!(images.placements.len(), 1);
    assert_eq!((images.placements[0].row, images.placements[0].col), (2, 1));
    feed(&mut t, b"\x1b[3;2Hx");
    t.resize(Size::new(8, 5));
    let images = t.visible_images();
    assert_eq!(images.placements.len(), 1);
    assert_eq!(images.placements[0].col, 6);
}
