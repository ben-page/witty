use super::*;

#[test]
fn the_cursor_is_rewritten_when_it_moves_or_its_cell_turns_wide() {
    let mut g = GridView::new(10, 6);
    let mut fm = drawn(&mut g);
    assert!(!frame(&mut fm, &mut g).cursor, "it did not move");

    g.cursor.col = 3;
    g.cursor.row = 2;
    assert!(frame(&mut fm, &mut g).cursor, "moved");
    assert!(!frame(&mut fm, &mut g).cursor, "still");

    cell_mut(&mut g, 2 * 10 + 3).style.flags |= flags::WIDE;
    assert!(frame(&mut fm, &mut g).cursor, "its cell turned wide");
    assert!(!frame(&mut fm, &mut g).cursor);

    g.cursor.visible = !g.cursor.visible;
    assert!(frame(&mut fm, &mut g).cursor, "shown or hidden");

    // A cursor outside the grid is remembered like any other, and is never wide.
    g.cursor.col = 50;
    assert!(frame(&mut fm, &mut g).cursor);
    assert!(!frame(&mut fm, &mut g).cursor);

    assert!(
        frame_at(&mut fm, &mut g, 9, VP).cursor,
        "a full rebuild rewrites it"
    );
}

#[test]
fn a_focus_change_rewrites_the_cursor_and_rebuilds_no_row() {
    let mut grid = GridView::new(4, 3);
    let mut fm = drawn(&mut grid);
    grid.focus = PaneFocus::Unfocused;
    let seen = frame(&mut fm, &mut grid);
    assert!(!seen.full && seen.rows.is_empty(), "{seen:?}");
    assert!(seen.cursor, "the hollow cursor is written");
    assert!(!frame(&mut fm, &mut grid).cursor, "then left alone");
    grid.focus = PaneFocus::Focused;
    assert!(frame(&mut fm, &mut grid).cursor, "and back");
}

#[test]
fn the_cursor_is_rewritten_when_its_cell_changes_colour() {
    let mut g = GridView::new(10, 6);
    g.cursor.col = 3;
    g.cursor.row = 2;
    g.cursor.visible = true;
    let at = 2 * 10 + 3;
    let mut fm = drawn(&mut g);
    assert!(!frame(&mut fm, &mut g).cursor, "nothing changed");

    // Inverse video turns on under a cursor that did not move.
    cell_mut(&mut g, at).style.flags |= flags::INVERSE;
    assert!(frame(&mut fm, &mut g).cursor, "inverse video");
    assert!(!frame(&mut fm, &mut g).cursor, "still");

    // A selection covers it, then lets go, with no dirty row marked by the caller.
    g.selection = Some(sel((2, 0), (2, 9)));
    assert!(frame(&mut fm, &mut g).cursor, "selected");
    assert!(!frame(&mut fm, &mut g).cursor);
    g.selection = Some(sel((2, 5), (2, 9)));
    assert!(frame(&mut fm, &mut g).cursor, "deselected");

    // A search match covers it: the current one, then another.
    g.selection = None;
    frame(&mut fm, &mut g);
    g.search_current = Some(sel((2, 3), (2, 3)));
    assert!(frame(&mut fm, &mut g).cursor, "current match");
    g.search_current = None;
    g.search_matches = vec![sel((2, 0), (2, 4))];
    assert!(frame(&mut fm, &mut g).cursor, "another match");
    assert!(!frame(&mut fm, &mut g).cursor);
    g.search_matches = vec![sel((3, 0), (3, 4))];
    assert!(frame(&mut fm, &mut g).cursor, "the match left the cell");

    // A cell of another colour elsewhere changes nothing for the cursor.
    cell_mut(&mut g, 0).style.flags |= flags::INVERSE;
    assert!(!frame(&mut fm, &mut g).cursor, "another cell");

    // The spacer half of a wide character reads the first half.
    g.cursor.col = 4;
    cell_mut(&mut g, at).style.flags |= flags::WIDE;
    cell_mut(&mut g, at + 1).wide_spacer = true;
    frame(&mut fm, &mut g);
    cell_mut(&mut g, at).style.flags ^= flags::INVERSE;
    assert!(
        frame(&mut fm, &mut g).cursor,
        "the first half changed colour"
    );

    // A hidden cursor, or one outside the grid, is not rewritten for a cell it is not on.
    g.cursor.visible = false;
    frame(&mut fm, &mut g);
    cell_mut(&mut g, at).style.flags ^= flags::INVERSE;
    assert!(!frame(&mut fm, &mut g).cursor, "hidden");
    g.cursor.visible = true;
    g.cursor.col = 50;
    frame(&mut fm, &mut g);
    g.selection = Some(sel((0, 0), (5, 9)));
    assert!(!frame(&mut fm, &mut g).cursor, "outside the grid");
}
