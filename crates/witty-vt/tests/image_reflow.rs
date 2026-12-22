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
