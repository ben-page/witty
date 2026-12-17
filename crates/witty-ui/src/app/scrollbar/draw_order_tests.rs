//! The scrollbars' draw order against the scratch terminal.

use egui::{Rect, Shape};
use witty_protocol::SplitDir;

use crate::app::ClientApp;
use crate::app::pointer_tests::thumb_of;
use crate::app::test_support::{FrameIn, shapes, split, term, term_view, with_scratch};

/// The index of the first rect shape in `all` that is `want`, give or take
/// the pixel snapping.
fn drawn(all: &[&Shape], want: Rect) -> usize {
    let near = |a: Rect, b: Rect| (a.min - b.min).length() < 1.0 && (a.max - b.max).length() < 1.0;
    all.iter()
        .position(|s| matches!(s, Shape::Rect(r) if near(r.rect, want)))
        .unwrap_or_else(|| panic!("{want:?} is drawn"))
}

#[test]
fn the_scratch_terminal_covers_the_tab_bars_and_draws_its_own_over_its_fill() {
    let mut app = ClientApp::for_test();
    app.show(with_scratch(
        split(SplitDir::Right, term(1), term(2)),
        term(9),
    ));
    // Terminal 1 is scrolled back to its oldest line: its thumb is at the
    // top, under the scratch terminal.
    app.add_term(term(1), term_view(80, 24, 100, 100));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    app.add_term(term(9), term_view(80, 10, 100, 5));
    app.settle();
    let fill = app
        .mirror
        .scratch_rect()
        .expect("the scratch terminal is shown");
    let tab_thumb = thumb_of(&app, term(1));
    let scratch_thumb = thumb_of(&app, term(9));
    assert!(
        tab_thumb.intersects(fill),
        "the tab's thumb {tab_thumb:?} is not under the fill {fill:?}"
    );
    let out = app.frame(FrameIn::idle());
    let all = shapes(&out);
    let (under, over, own) = (
        drawn(&all, tab_thumb),
        drawn(&all, fill),
        drawn(&all, scratch_thumb),
    );
    assert!(
        under < over && over < own,
        "the draw order is tab thumb {under}, fill {over}, scratch thumb {own}"
    );
}
