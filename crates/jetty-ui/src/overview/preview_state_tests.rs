//! The preview's tests that need no overlay: which rows of a terminal fit
//! the preview, and how they are copied. Logic level only.

use jetty_render::GridView;

use super::preview_state::PreviewGrid;
use super::tests::t;
use super::visible_rows;

#[test]
fn visible_rows_keeps_the_cursor_row() {
    // The grid fits: every row.
    assert_eq!(visible_rows(10, 24, 3), 0..10);
    assert_eq!(visible_rows(24, 24, 23), 0..24);
    // Cursor near the bottom: bottom-anchored.
    assert_eq!(visible_rows(50, 20, 49), 30..50);
    assert_eq!(visible_rows(50, 20, 35), 30..50);
    assert_eq!(visible_rows(50, 20, 30), 30..50);
    // Cursor higher up: the view ends at the cursor row.
    assert_eq!(visible_rows(50, 20, 29), 10..30);
    assert_eq!(visible_rows(50, 20, 5), 0..20);
    assert_eq!(visible_rows(50, 20, 0), 0..20);
    // A cursor past the grid counts as its last row; nothing fits: nothing.
    assert_eq!(visible_rows(50, 20, 900), 30..50);
    assert_eq!(visible_rows(50, 0, 10), 0..0);
    assert_eq!(visible_rows(0, 20, 0), 0..0);
}

/// A grid of `rows` rows, row `r` reading `r` in its first cell.
fn numbered(cols: u16, rows: u16, cursor_row: u16) -> GridView {
    let mut g = GridView::new(cols, rows);
    for r in 0..rows {
        g.row_mut(r)[0].text = r.to_string();
    }
    g.cursor.row = cursor_row;
    g.cursor.col = 1;
    g.cursor.visible = true;
    g.mark_clean();
    g
}

fn first_cells(g: &GridView) -> Vec<String> {
    (0..g.rows()).map(|r| g.row(r)[0].text.clone()).collect()
}

#[test]
fn preview_grid_copies_the_rows_that_fit() {
    let src = numbered(80, 10, 9);
    let mut p = PreviewGrid::default();
    p.sync(t(3), &src, (40, 4));
    assert_eq!((p.grid().cols(), p.grid().rows()), (40, 4));
    assert_eq!(first_cells(p.grid()), ["6", "7", "8", "9"]);
    assert_eq!((p.grid().cursor.row, p.grid().cursor.col), (3, 1));
    assert!(p.grid().cursor.visible);

    // Nothing changed: nothing copied, nothing dirty.
    p.grid_mut().mark_clean();
    p.sync(t(3), &src, (40, 4));
    assert_eq!(p.grid().dirty_rows(), [] as [u16; 0]);

    // Marked stale with every row unchanged: the rows are compared and none is taken for
    // writing, so none turns dirty (the preview copies on every frame it is stale).
    p.mark_stale();
    p.sync(t(3), &src, (40, 4));
    assert_eq!(
        p.grid().dirty_rows(),
        [] as [u16; 0],
        "unchanged rows stay clean"
    );

    // An update marks it stale: only the changed row is dirty.
    let mut src = src;
    src.row_mut(8)[0].text = "x".into();
    p.mark_stale();
    p.sync(t(3), &src, (40, 4));
    assert_eq!(p.grid().dirty_rows(), [2]);
    assert_eq!(first_cells(p.grid()), ["6", "7", "x", "9"]);

    // A cursor past the shown columns is hidden; a grid that fits is whole.
    let mut narrow = numbered(80, 3, 0);
    narrow.cursor.col = 60;
    p.sync(t(4), &narrow, (40, 4));
    assert_eq!((p.grid().cols(), p.grid().rows()), (40, 3));
    assert!(!p.grid().cursor.visible);
}
