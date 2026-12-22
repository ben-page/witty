//! The preview's tests that need no overlay: which rows of a terminal fit
//! the preview, and how they are copied. Logic level only.

use witty_render::GridView;

use super::preview_state::PreviewGrid;
use super::tests::t;
use super::{visible_cols, visible_rows};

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
    p.sync(t(3), &src, (40, 4), false, false);
    assert_eq!((p.grid().cols(), p.grid().rows()), (40, 4));
    assert_eq!(first_cells(p.grid()), ["6", "7", "8", "9"]);
    assert_eq!((p.grid().cursor.row, p.grid().cursor.col), (3, 1));
    assert!(p.grid().cursor.visible);

    // Nothing changed: nothing copied, nothing dirty.
    p.grid_mut().mark_clean();
    p.sync(t(3), &src, (40, 4), false, false);
    assert_eq!(p.grid().dirty_rows(), [] as [u16; 0]);

    // Marked stale with every row unchanged: the rows are compared and none is taken for
    // writing, so none turns dirty (the preview copies on every frame it is stale).
    p.mark_stale();
    p.sync(t(3), &src, (40, 4), false, false);
    assert_eq!(
        p.grid().dirty_rows(),
        [] as [u16; 0],
        "unchanged rows stay clean"
    );

    // An update marks it stale: only the changed row is dirty.
    let mut src = src;
    src.row_mut(8)[0].text = "x".into();
    p.mark_stale();
    p.sync(t(3), &src, (40, 4), false, false);
    assert_eq!(p.grid().dirty_rows(), [2]);
    assert_eq!(first_cells(p.grid()), ["6", "7", "x", "9"]);

    // A cursor past the shown columns is hidden; a grid that fits is whole.
    let mut narrow = numbered(80, 3, 0);
    narrow.cursor.col = 60;
    p.sync(t(4), &narrow, (40, 4), false, false);
    assert_eq!((p.grid().cols(), p.grid().rows()), (40, 3));
    assert!(!p.grid().cursor.visible);
}

#[test]
fn visible_cols_keeps_the_cursor_column() {
    // The cursor is the last column shown, then one past it, then far off.
    assert_eq!(visible_cols(200, 80, Some(79), 0), 0);
    assert_eq!(visible_cols(200, 80, Some(80), 0), 1);
    assert_eq!(visible_cols(200, 80, Some(150), 0), 71);
    // Back inside the view: it stays; before it: the least shift left.
    assert_eq!(visible_cols(200, 80, Some(10), 71), 10);
    assert_eq!(visible_cols(200, 80, Some(100), 71), 71);
    // Everything fits; a hidden cursor keeps the view; a cursor past the grid is its last column.
    assert_eq!(visible_cols(60, 80, Some(59), 5), 0);
    assert_eq!(visible_cols(200, 80, None, 40), 40);
    assert_eq!(visible_cols(200, 80, Some(900), 0), 120);
    // A view that would run past the grid (the fit grew) is pulled back.
    assert_eq!(visible_cols(100, 80, None, 70), 20);
}

/// A 200-column, 3-row grid whose cells read their column number, cursor on row 0.
fn wide(cursor_col: u16) -> GridView {
    let mut g = GridView::new(200, 3);
    for r in 0..3 {
        for (c, cell) in g.row_mut(r).iter_mut().enumerate() {
            cell.text = c.to_string();
        }
    }
    g.cursor.row = 0;
    g.cursor.col = cursor_col;
    g.cursor.visible = true;
    g.mark_clean();
    g
}

fn row_texts(g: &GridView, row: u16) -> Vec<String> {
    g.row(row).iter().map(|c| c.text.clone()).collect()
}

#[test]
fn an_unfocused_preview_stays_anchored_left() {
    let mut p = PreviewGrid::default();
    p.sync(t(3), &wide(150), (80, 3), false, false);
    assert_eq!(p.grid().cols(), 80);
    assert_eq!(row_texts(p.grid(), 0)[0], "0");
    assert_eq!(row_texts(p.grid(), 0)[79], "79");
    assert!(!p.grid().cursor.visible);
}

#[test]
fn a_focused_preview_shows_the_cursor_column() {
    let mut p = PreviewGrid::default();
    p.sync(t(3), &wide(150), (80, 3), true, false);
    assert_eq!(p.grid().cols(), 80);
    assert_eq!(row_texts(p.grid(), 1)[0], "71");
    assert_eq!(row_texts(p.grid(), 1)[79], "150");
    assert!(p.grid().cursor.visible);
    assert_eq!(p.grid().cursor.col, 79);

    // The cursor moves back inside the view: nothing moves, the cursor does.
    p.grid_mut().mark_clean();
    p.mark_stale();
    p.sync(t(3), &wide(100), (80, 3), true, false);
    assert_eq!(row_texts(p.grid(), 0)[0], "71");
    assert_eq!(p.grid().cursor.col, 29);
    assert_eq!(p.grid().dirty_rows(), [] as [u16; 0]);

    // Past the left edge: the left columns come back.
    p.mark_stale();
    p.sync(t(3), &wide(10), (80, 3), true, false);
    assert_eq!(row_texts(p.grid(), 0)[0], "10");
    assert_eq!(p.grid().cursor.col, 0);

    // Losing the keys anchors it left again.
    p.sync(t(3), &wide(10), (80, 3), false, false);
    assert_eq!(row_texts(p.grid(), 0)[0], "0");
}

#[test]
fn a_preview_recrops_when_its_terminal_is_resized() {
    let mut p = PreviewGrid::default();
    p.sync(t(3), &wide(150), (80, 3), true, false);
    assert_eq!(row_texts(p.grid(), 0)[0], "71");
    // Its window shrinks it to 100 columns, the cursor at 20.
    let mut small = GridView::new(100, 3);
    for r in 0..3 {
        for (c, cell) in small.row_mut(r).iter_mut().enumerate() {
            cell.text = format!("s{c}");
        }
    }
    small.cursor.col = 20;
    small.cursor.visible = true;
    p.sync(t(3), &small, (80, 3), true, false);
    assert_eq!(p.grid().cols(), 80);
    assert_eq!(row_texts(p.grid(), 0)[0], "s0");
    assert_eq!(row_texts(p.grid(), 2)[79], "s79");
    assert_eq!(p.grid().cursor.col, 20);
}

#[test]
fn a_focused_preview_follows_a_preedits_caret_under_a_hidden_cursor() {
    // The program hid its cursor; an input method's preedit is drawn, so
    // the cursor is the caret.
    let mut hidden = wide(150);
    hidden.cursor.visible = false;
    let mut p = PreviewGrid::default();
    p.sync(t(3), &hidden, (80, 3), true, false);
    assert_eq!(
        row_texts(p.grid(), 0)[0],
        "0",
        "no preedit: nothing to follow"
    );
    p.mark_stale();
    p.sync(t(3), &hidden, (80, 3), true, true);
    assert_eq!(row_texts(p.grid(), 0)[0], "71", "the caret is in view");
    assert_eq!(p.grid().cursor.col, 79);
    // Unfocused, nothing follows.
    p.sync(t(3), &hidden, (80, 3), false, true);
    assert_eq!(row_texts(p.grid(), 0)[0], "0");
}

/// A 200-column, 1-row grid with a wide character at columns `c..c + 1` (a bold, coloured wide
/// cell and its spacer), cursor at `cursor_col`.
fn with_wide_at(c: usize, cursor_col: u16) -> GridView {
    let mut g = wide(cursor_col);
    let style = witty_protocol::Style {
        bg: witty_protocol::Color::Indexed(4),
        flags: witty_protocol::flags::WIDE,
        ..witty_protocol::Style::default()
    };
    let row = g.row_mut(0);
    row[c].text = "漢".into();
    row[c].style = style;
    row[c + 1].text.clear();
    row[c + 1].style = style;
    row[c + 1].wide_spacer = true;
    g.mark_clean();
    g
}

#[test]
fn a_crop_starting_on_a_wide_spacer_shows_a_blank_there() {
    let mut p = PreviewGrid::default();
    // Cursor at 150 with 80 columns fit: the crop starts at 71. The wide char spans 70..71.
    let src = with_wide_at(70, 150);
    p.sync(t(3), &src, (80, 3), true, false);
    let first = &p.grid().row(0)[0];
    assert!(!first.wide_spacer, "no spacer at the left edge");
    assert!(first.text.is_empty(), "blank, not a half glyph");
    assert_eq!(
        first.style.bg,
        witty_protocol::Color::Indexed(4),
        "keeps its background"
    );
    assert_eq!(
        first.style.flags & witty_protocol::flags::WIDE,
        0,
        "not drawn double width"
    );
    assert_eq!(p.grid().row(0)[1].text, "72");

    // Unchanged rows stay clean on the next stale sync.
    p.grid_mut().mark_clean();
    p.mark_stale();
    p.sync(t(3), &src, (80, 3), true, false);
    assert_eq!(p.grid().dirty_rows(), [] as [u16; 0]);
}

#[test]
fn a_crop_starting_on_a_wide_character_keeps_it_whole() {
    let mut p = PreviewGrid::default();
    let src = with_wide_at(71, 150);
    p.sync(t(3), &src, (80, 3), true, false);
    let row = p.grid().row(0);
    assert_eq!(row[0].text, "漢");
    assert!(row[1].wide_spacer);
}

#[test]
fn a_crop_through_a_flag_keeps_the_pairs_after_it() {
    use witty_render::FlagLead::{First, Second};
    // `🇬🇧🇫🇷` at columns 70..74, under a cursor that puts the crop's first column on `🇧`.
    let mut src = wide(150);
    for (c, text) in (70..).zip(["🇬", "🇧", "🇫", "🇷"]) {
        src.row_mut(0)[c].text = text.into();
    }
    let mut p = PreviewGrid::default();
    p.sync(t(3), &src, (80, 3), true, false);
    assert_eq!(row_texts(p.grid(), 0)[0], "🇧");
    assert_eq!(p.grid().flag_lead(0), Second);
    assert_eq!(p.grid().flag_lead(1), First);

    // The same cells once the half before them is gone: only the pairing changed.
    p.grid_mut().mark_clean();
    src.row_mut(0)[70].text = "x".into();
    p.mark_stale();
    p.sync(t(3), &src, (80, 3), true, false);
    assert_eq!(p.grid().flag_lead(0), First);
    assert_eq!(p.grid().dirty_rows(), [0]);
}
