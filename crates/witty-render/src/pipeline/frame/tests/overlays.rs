use super::*;

#[test]
fn a_selection_change_marks_old_and_new_rows() {
    let mut g = GridView::new(10, 6);
    let mut fm = drawn(&mut g);

    g.selection = Some(sel((1, 4), (2, 3)));
    assert_eq!(partial(&mut fm, &mut g), [1, 2], "new selection");
    assert_eq!(partial(&mut fm, &mut g), [] as [u16; 0], "unchanged");

    g.selection = Some(sel((4, 0), (4, 9)));
    assert_eq!(partial(&mut fm, &mut g), [1, 2, 4], "old and new");

    g.selection = None;
    assert_eq!(partial(&mut fm, &mut g), [4], "cleared");

    // Adversarial: a selection ending below the last row is clamped to the grid.
    g.selection = Some(sel((4, 2), (40, 1)));
    assert_eq!(partial(&mut fm, &mut g), [4, 5]);
    // One wholly below the grid marks nothing of its own; the old one's rows still rebuild.
    g.selection = Some(sel((7, 0), (9, 0)));
    assert_eq!(partial(&mut fm, &mut g), [4, 5]);
    g.selection = Some(sel((7, 0), (8, 0)));
    assert_eq!(partial(&mut fm, &mut g), [] as [u16; 0]);
}

#[test]
fn a_search_change_marks_old_and_new_rows() {
    let mut g = GridView::new(10, 6);
    let mut fm = drawn(&mut g);

    g.search_current = Some(sel((3, 0), (3, 2)));
    g.search_matches
        .extend([sel((0, 1), (0, 2)), sel((5, 0), (5, 1))]);
    assert_eq!(partial(&mut fm, &mut g), [0, 3, 5], "new highlights");
    assert_eq!(partial(&mut fm, &mut g), [] as [u16; 0], "unchanged");

    // The current match moves to another match: both rows rebuild, and the old one's.
    g.search_current = Some(sel((5, 0), (5, 1)));
    g.search_matches.clear();
    g.search_matches
        .extend([sel((0, 1), (0, 2)), sel((3, 0), (3, 2))]);
    assert_eq!(partial(&mut fm, &mut g), [0, 3, 5]);

    g.search_current = None;
    g.search_matches.clear();
    assert_eq!(partial(&mut fm, &mut g), [0, 3, 5], "cleared");

    // Adversarial: a match ending below the last row is clamped.
    g.search_matches.push(sel((2, 0), (99, 0)));
    assert_eq!(partial(&mut fm, &mut g), [2, 3, 4, 5]);
}

#[test]
fn dirty_rows_are_sorted_unique_and_inside_the_grid() {
    let mut g = GridView::new(10, 6);
    let mut fm = drawn(&mut g);
    // Adversarial: duplicates, any order, and rows past the grid.
    g.dirty_rows_for_test()
        .extend([5, 2, 2, 99, 0, 5, u16::MAX, 6]);
    g.selection = Some(sel((2, 0), (3, 0)));
    assert_eq!(partial(&mut fm, &mut g), [0, 2, 3, 5]);
    assert_eq!(g.dirty_rows(), [] as [u16; 0], "the plan drains dirty_rows");
}

fn link_on_rows(first: u16, last: u16) -> Vec<SelRange> {
    vec![SelRange {
        start: (first, 3),
        end: (last, 7),
        block: false,
    }]
}

/// The rows `mark_link_rows` marks, sorted, once each.
fn link_marked(last: &mut Option<(Vec<SelRange>, LinkLook)>, grid: &GridView) -> Vec<u16> {
    let mut dirty = Vec::new();
    mark_link_rows(last, grid.link.as_ref(), grid.rows(), &mut dirty);
    dirty.sort_unstable();
    dirty.dedup();
    dirty
}

#[test]
fn link_changes_mark_old_and_new_rows_dirty() {
    let mut grid = GridView::new(10, 8);
    let mut last = None;
    assert_eq!(
        link_marked(&mut last, &grid),
        [] as [u16; 0],
        "no link either way"
    );
    grid.link = Some((link_on_rows(2, 3), LinkLook::Hover));
    assert_eq!(link_marked(&mut last, &grid), [2, 3], "a new link");
    assert_eq!(link_marked(&mut last, &grid), [] as [u16; 0], "unchanged");
    grid.link = Some((link_on_rows(2, 3), LinkLook::Armed));
    assert_eq!(
        link_marked(&mut last, &grid),
        [2, 3],
        "armed: its rows again"
    );
    grid.link = Some((link_on_rows(5, 9), LinkLook::Armed));
    assert_eq!(
        link_marked(&mut last, &grid),
        [2, 3, 5, 6, 7],
        "old and new, within the grid"
    );
    grid.link = None;
    assert_eq!(
        link_marked(&mut last, &grid),
        [5, 6, 7],
        "gone: its old rows"
    );
    assert_eq!(last, None);
}
