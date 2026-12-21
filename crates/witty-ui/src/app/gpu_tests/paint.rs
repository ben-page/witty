//! Where the window's frames paint the panes: a terminal sized elsewhere (a
//! preview typed into it) at its own size on the grid's bottom-left corner,
//! cut at the grid; any other on the pane's grid, one still awaiting its
//! pane's size included.

use egui::{FullOutput, Rect, Shape};

use super::super::pane_size_tests::{taken_rect, taken_while_away};
use super::super::test_gpu::TestGpu;
use super::super::test_support::term;

/// The rect and the clip rect of each paint callback in `out`.
fn callbacks(out: &FullOutput) -> Vec<(Rect, Rect)> {
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            Shape::Callback(cb) => Some((cb.rect, c.clip_rect)),
            _ => None,
        })
        .collect()
}

#[test]
#[ignore = "needs a GPU"]
fn a_smaller_terminal_paints_bottom_left() {
    let gpu = TestGpu::new();
    let mut app = taken_while_away(|_| {});
    let out = app.gpu_frame(&gpu);
    let (grid1, grid2) = (app.pane_rects(term(1)).0, app.pane_rects(term(2)).0);
    let painted = callbacks(&out);
    // Terminal 1 at `TAKEN`, cut at its pane's grid; terminal 2 as before.
    assert!(
        painted.contains(&(taken_rect(&app), grid1)),
        "{painted:?} paints terminal 1 at {:?} in {grid1:?}",
        taken_rect(&app)
    );
    assert!(painted.contains(&(grid2, grid2)), "{painted:?}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_larger_terminal_paints_its_bottom_rows_cut_at_the_pane() {
    let gpu = TestGpu::new();
    let mut app = taken_while_away(|_| {});
    let grid = app.pane_rects(term(1)).0;
    // Taller and wider than the pane by 10 cells: it reaches past the
    // window's top.
    let (cols, rows) = super::super::overview_tests::pane_size(&app, term(1));
    let larger = super::super::pane_size_tests::sized(1, 3, (cols + 10, rows + 10));
    app.deliver(witty_protocol::ServerMsg::TermUpdate(larger));
    let out = app.gpu_frame(&gpu);
    let drawn = app.drawn_grid(term(1));
    assert!(drawn.top() < 0.0, "{drawn:?} reaches past the window's top");
    assert_eq!(drawn.left_bottom(), grid.left_bottom());
    let painted = callbacks(&out);
    assert!(painted.contains(&(drawn, grid)), "{painted:?}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_new_terminal_awaiting_its_panes_size_paints_on_the_grid() {
    let gpu = TestGpu::new();
    let mut app = super::super::ClientApp::for_test();
    app.show(super::super::test_support::split(
        witty_protocol::SplitDir::Right,
        term(1),
        term(2),
    ));
    app.gpu_frame(&gpu);
    // The server's first screens, at its first size, before the panes' sizes land.
    for t in [1, 2] {
        let first = super::super::pane_size_tests::sized(t, 1, (80, 24));
        app.deliver(witty_protocol::ServerMsg::TermUpdate(first));
    }
    let out = app.gpu_frame(&gpu);
    let painted = callbacks(&out);
    for t in [1, 2] {
        let grid = app.pane_rects(term(t)).0;
        assert!(painted.contains(&(grid, grid)), "{t}: {painted:?}");
    }
}
