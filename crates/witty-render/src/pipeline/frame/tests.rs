use super::*;
use crate::grid::{CURSOR_SLOTS, PaneFocus, SLOTS_PER_CELL};
use crate::pipeline::INSTANCE_SIZE;
use witty_protocol::flags;

const VP: [f32; 2] = [80.0, 48.0];

/// The cell at row-major index `i`, marking its row (the only way to write one).
fn cell_mut(g: &mut GridView, i: usize) -> &mut witty_protocol::DecodedCell {
    let cols = usize::from(g.cols());
    &mut g.row_mut(u16::try_from(i / cols).unwrap())[i % cols]
}

fn palette() -> Palette {
    Palette::new(&witty_config::ColorScheme::default())
}

/// What one frame's plan said, copied out of the borrow.
#[derive(Debug, PartialEq)]
struct Seen {
    full: bool,
    clear: bool,
    rows: Vec<u16>,
    cursor: bool,
    slots: u64,
    new_buffer: Option<u64>,
}

/// Plans a frame at `epoch` and `viewport_px`, then records it as settled, as `prepare` does.
fn frame_at(fm: &mut FrameMemory, grid: &mut GridView, epoch: u64, viewport_px: [f32; 2]) -> Seen {
    let plan = fm
        .plan(grid, epoch, viewport_px, &palette())
        .expect("a drawable grid");
    let seen = Seen {
        full: plan.full,
        clear: plan.clear,
        rows: plan.rows.to_vec(),
        cursor: plan.cursor.is_some(),
        slots: plan.slots,
        new_buffer: plan.new_buffer,
    };
    fm.settle(Some(epoch));
    seen
}

fn frame(fm: &mut FrameMemory, grid: &mut GridView) -> Seen {
    frame_at(fm, grid, 0, VP)
}

/// Rows rebuilt by a frame that is not expected to rebuild in full.
fn partial(fm: &mut FrameMemory, grid: &mut GridView) -> Vec<u16> {
    let seen = frame(fm, grid);
    assert!(!seen.full, "expected a partial frame, got {seen:?}");
    seen.rows
}

/// A memory that has drawn `grid` once, settled.
fn drawn(grid: &mut GridView) -> FrameMemory {
    let mut fm = FrameMemory::new(device_slots());
    frame(&mut fm, grid);
    fm
}

fn sel(start: (u16, u16), end: (u16, u16)) -> SelRange {
    SelRange {
        start,
        end,
        block: false,
    }
}

fn slots_for(cols: u16, rows: u16) -> u64 {
    1 + u64::from(cols) * u64::from(rows) * SLOTS_PER_CELL as u64 + CURSOR_SLOTS as u64
}

/// The capacity a buffer for `slots` is made with: the slots plus an eighth.
fn sized(slots: u64) -> u64 {
    slots + slots / 8
}

/// Instance slots one buffer holds on a device with wgpu's default limits (256 MiB), the limits
/// egui-wgpu and the GPU tests request.
fn device_slots() -> u64 {
    egui_wgpu::wgpu::Limits::default().max_buffer_size / INSTANCE_SIZE
}

#[test]
fn first_frame_rebuilds_every_row() {
    let mut g = GridView::new(4, 3);
    let mut fm = FrameMemory::new(device_slots());
    let seen = frame(&mut fm, &mut g);
    let slots = slots_for(4, 3);
    assert_eq!(
        seen,
        Seen {
            full: true,
            clear: true,
            rows: vec![0, 1, 2],
            cursor: true,
            slots,
            new_buffer: Some(sized(slots)),
        }
    );
    assert_eq!(g.dirty_rows(), [] as [u16; 0], "the plan drains dirty_rows");
}

#[test]
fn a_clean_frame_rebuilds_nothing() {
    let mut g = GridView::new(4, 3);
    let mut fm = drawn(&mut g);
    let seen = frame(&mut fm, &mut g);
    assert_eq!(
        seen,
        Seen {
            full: false,
            clear: false,
            rows: vec![],
            cursor: false,
            slots: slots_for(4, 3),
            new_buffer: None,
        }
    );
}

#[test]
fn a_new_epoch_or_dimension_rebuilds_all() {
    let mut g = GridView::new(4, 3);
    let mut fm = drawn(&mut g);

    let seen = frame_at(&mut fm, &mut g, 1, VP);
    assert!(seen.full && seen.clear, "new epoch");
    assert_eq!(seen.rows, [0, 1, 2]);
    assert!(seen.cursor, "a full rebuild rewrites the cursor");
    assert!(!frame_at(&mut fm, &mut g, 1, VP).full, "the epoch was seen");

    let seen = frame_at(&mut fm, &mut g, 1, [81.0, 48.0]);
    assert!(!seen.full, "a new viewport alone");

    g.resize(4, 5);
    g.mark_clean();
    let seen = frame_at(&mut fm, &mut g, 1, [81.0, 48.0]);
    assert!(seen.full, "new dimensions, though no row was marked");
    assert_eq!(seen.rows, [0, 1, 2, 3, 4]);

    // A frame whose atlas never settled: the next one rebuilds in full at the same epoch.
    let plan = fm
        .plan(&mut g, 1, [81.0, 48.0], &palette())
        .expect("drawable");
    assert!(!plan.full);
    fm.settle(None);
    let seen = frame_at(&mut fm, &mut g, 1, [81.0, 48.0]);
    assert!(seen.full, "an unsettled frame forces a full rebuild");
}

#[test]
fn a_viewport_only_change_plans_no_rows() {
    let mut g = GridView::new(4, 3);
    let mut fm = drawn(&mut g);

    // A sub-cell drag of the window edge, then a step in height: the clear follows, no row.
    for vp in [[81.0, 48.0], [81.0, 50.5]] {
        let seen = frame_at(&mut fm, &mut g, 0, vp);
        assert_eq!(
            seen,
            Seen {
                full: false,
                clear: true,
                rows: vec![],
                cursor: false,
                slots: slots_for(4, 3),
                new_buffer: None,
            },
            "{vp:?}"
        );
    }
    let seen = frame_at(&mut fm, &mut g, 0, [81.0, 50.5]);
    assert!(
        !seen.clear && seen.rows.is_empty(),
        "the size was seen: {seen:?}"
    );

    // A row written in the same frame is rebuilt alone.
    cell_mut(&mut g, 4 + 1).text = "x".into();
    let seen = frame_at(&mut fm, &mut g, 0, VP);
    assert!(!seen.full && seen.clear, "{seen:?}");
    assert_eq!(seen.rows, [1]);
}

#[test]
fn a_viewport_change_keeps_what_else_the_frame_changed() {
    let mut g = GridView::new(4, 3);
    let mut fm = drawn(&mut g);

    // A selection made while the edge is dragged: its rows, and only those.
    g.selection = Some(sel((1, 0), (2, 3)));
    let seen = frame_at(&mut fm, &mut g, 0, [81.0, 48.0]);
    assert!(!seen.full && seen.clear, "{seen:?}");
    assert_eq!(seen.rows, [1, 2]);

    // The cursor moved in the same frame: it is rewritten.
    g.cursor.col = 2;
    g.cursor.row = 1;
    let seen = frame_at(&mut fm, &mut g, 0, VP);
    assert!(!seen.full && seen.clear && seen.cursor, "{seen:?}");
    assert!(seen.rows.is_empty(), "{seen:?}");

    // The grid resized in the same frame: every row.
    g.resize(5, 3);
    g.mark_clean();
    let seen = frame_at(&mut fm, &mut g, 0, [101.0, 48.0]);
    assert!(seen.full && seen.clear, "{seen:?}");
    assert_eq!(seen.rows, [0, 1, 2]);

    // The epoch moved in the same frame (an eviction, a colour change): every row.
    let seen = frame_at(&mut fm, &mut g, 1, [100.0, 48.0]);
    assert!(seen.full && seen.clear, "{seen:?}");
    assert_eq!(seen.rows, [0, 1, 2]);

    // A frame whose rows never settled: the next one, at a new size, rebuilds in full.
    let plan = fm
        .plan(&mut g, 1, [100.0, 49.0], &palette())
        .expect("drawable");
    assert!(!plan.full && plan.clear);
    fm.settle(None);
    let seen = frame_at(&mut fm, &mut g, 1, [100.0, 50.0]);
    assert!(seen.full && seen.clear, "{seen:?}");
}

#[test]
fn a_new_cell_size_plans_every_row() {
    use crate::atlas::{TEST_FAMILY, test_atlas};
    use crate::pipeline::cpu::CpuState;
    use witty_config::{ColorScheme, FontSettings};

    let mut cpu = CpuState::new(test_atlas(TEST_FAMILY), false, &ColorScheme::default());
    let mut g = GridView::new(4, 3);
    let mut fm = FrameMemory::new(device_slots());
    let cell = |cpu: &CpuState| (cpu.metrics().w, cpu.metrics().h);
    let vp_of = |(w, h): (f32, f32)| [w * 4.0, h * 3.0];
    let before = cell(&cpu);
    frame_at(&mut fm, &mut g, cpu.epoch(), vp_of(before));

    // A scale change (the window moved to a denser screen): the cells and the paint rect grow
    // together, in one frame.
    let mut font = FontSettings::default();
    font.family = Some(TEST_FAMILY.to_owned());
    cpu.set_font(&font, 2.0);
    let after = cell(&cpu);
    assert_ne!(before, after, "the scale changed the cell size");
    let seen = frame_at(&mut fm, &mut g, cpu.epoch(), vp_of(after));
    assert!(seen.full && seen.clear, "{seen:?}");
    assert_eq!(seen.rows, [0, 1, 2]);
}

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

#[test]
fn growth_forces_a_full_rebuild() {
    let mut g = GridView::new(4, 3);
    let mut fm = drawn(&mut g);
    let slots = slots_for(4, 3);
    // The buffer is too small for the same grid, epoch and viewport (white box: the only other
    // way to grow is a resize, which forces a full rebuild by itself).
    fm.capacity = 1;
    let seen = frame(&mut fm, &mut g);
    assert!(seen.full);
    assert_eq!(seen.rows, [0, 1, 2]);
    assert_eq!(seen.new_buffer, Some(sized(slots)));
    assert!(frame(&mut fm, &mut g).new_buffer.is_none(), "grown once");

    // A smaller grid that needs half the buffer or more rebuilds in full but keeps the buffer.
    g.resize(4, 2);
    let seen = frame(&mut fm, &mut g);
    assert!(seen.full);
    assert_eq!(seen.new_buffer, None);
    assert_eq!(seen.slots, slots_for(4, 2));
}

#[test]
fn a_buffer_is_sized_to_its_slots() {
    // The bytes held at 200x50 and at a maximised terminal on a large screen (#224), 40 bytes a
    // slot: the slots in use plus an eighth, never a power of two.
    for (cols, rows, bytes) in [(200, 50, 3_150_200), (426, 113, 15_163_680)] {
        let mut g = GridView::new(cols, rows);
        let mut fm = FrameMemory::new(device_slots());
        assert_eq!(
            fm.held_bytes(),
            INSTANCE_SIZE,
            "a one-slot buffer before the first frame"
        );
        let seen = frame(&mut fm, &mut g);
        let slots = slots_for(cols, rows);
        assert_eq!(seen.new_buffer, Some(sized(slots)), "{cols}x{rows}");
        assert_eq!(fm.held_bytes(), bytes, "{cols}x{rows}");
        assert!(
            fm.held_bytes() * 4 <= slots * INSTANCE_SIZE * 5,
            "{cols}x{rows}: at most 1.25 times the slots in use"
        );
    }

    // A grid that grows within the eighth keeps its buffer; one row past it gets a new one.
    let mut g = GridView::new(200, 50);
    let mut fm = drawn(&mut g);
    g.resize(200, 56);
    assert_eq!(
        frame(&mut fm, &mut g).new_buffer,
        None,
        "78,405 of 78,755 slots"
    );
    g.resize(200, 57);
    assert_eq!(
        frame(&mut fm, &mut g).new_buffer,
        Some(sized(slots_for(200, 57)))
    );
}

#[test]
fn a_shrunk_grid_gives_bytes_back() {
    let mut g = GridView::new(426, 113);
    let mut fm = drawn(&mut g);
    assert_eq!(fm.held_bytes(), 15_163_680);

    // Under half the buffer: a new one, sized to the smaller grid, and a full rebuild.
    g.resize(200, 50);
    let seen = frame(&mut fm, &mut g);
    assert!(seen.full);
    assert_eq!(seen.new_buffer, Some(sized(slots_for(200, 50))));
    assert_eq!(fm.held_bytes(), 3_150_200);

    // At the boundary: 200x29 needs 40,605 of 78,755 slots (half or more) and keeps the buffer;
    // 200x28 needs 39,205 (under half) and gives it back.
    g.resize(200, 29);
    assert_eq!(frame(&mut fm, &mut g).new_buffer, None);
    assert_eq!(fm.held_bytes(), 3_150_200);
    g.resize(200, 28);
    assert_eq!(
        frame(&mut fm, &mut g).new_buffer,
        Some(sized(slots_for(200, 28)))
    );
    assert_eq!(fm.held_bytes(), sized(slots_for(200, 28)) * INSTANCE_SIZE);
}

#[test]
fn a_grid_over_the_device_limit_draws_the_rows_that_fit() {
    // 1000x1000 needs 7,000,005 slots (267 MiB); the default device holds 6,710,886 (256 MiB).
    let limit = device_slots();
    let mut g = GridView::new(1000, 1000);
    let mut fm = FrameMemory::new(limit);
    let plan = fm
        .plan(&mut g, 0, VP, &palette())
        .expect("the rows that fit are drawn");
    assert_eq!(plan.rows_drawn, 958, "958 rows of 7,000 slots fit");
    assert_eq!(plan.rows, (0..958).collect::<Vec<u16>>());
    assert_eq!(plan.slots, slots_for(1000, 958));
    assert_eq!(
        plan.new_buffer,
        Some(limit),
        "the eighth is cut at the limit"
    );
    fm.settle(Some(0));
    assert_eq!(fm.held_bytes(), 268_435_440);
    assert!(fm.held_bytes() <= egui_wgpu::wgpu::Limits::default().max_buffer_size);
    assert!(fm.over_limit, "logged");

    // A small limit, passed in: one slot short of a 4x3 grid draws two rows. A dirty row, a
    // selection and a search match below them mark nothing.
    let mut g = GridView::new(4, 3);
    let mut fm = FrameMemory::new(slots_for(4, 3) - 1);
    let seen = frame(&mut fm, &mut g);
    assert_eq!(seen.rows, [0, 1]);
    assert_eq!(seen.slots, slots_for(4, 2));
    assert!(fm.held_bytes() <= (slots_for(4, 3) - 1) * INSTANCE_SIZE);
    g.row_mut(2);
    g.selection = Some(sel((2, 0), (2, 3)));
    g.search_matches = vec![sel((2, 1), (2, 2))];
    let plan = fm.plan(&mut g, 0, VP, &palette()).expect("drawable");
    assert_eq!(plan.rows, [] as [u16; 0]);
    assert_eq!(plan.rows_drawn, 2);
    fm.settle(Some(0));
    assert!(fm.over_limit, "still over: logged once, not again");

    // A grid that fits again is drawn whole, and a later one over the limit logs again.
    g.resize(4, 2);
    let seen = frame(&mut fm, &mut g);
    assert_eq!(seen.rows, [0, 1]);
    assert!(!fm.over_limit);
    g.resize(4, 3);
    frame(&mut fm, &mut g);
    assert!(fm.over_limit);

    // Adversarial: not one row fits. Nothing is drawn, as for an empty grid.
    let mut fm = FrameMemory::new(slots_for(4, 1) - 1);
    assert!(fm.plan(&mut g, 0, VP, &palette()).is_none());
    assert!(fm.over_limit);
}

#[test]
fn an_inconsistent_grid_draws_nothing_then_rebuilds_all() {
    // The state of `mismatched_grid_does_not_panic`: cells shorter than cols * rows.
    let mut g = GridView::new(4, 3);
    let mut fm = drawn(&mut g);
    g.cells_vec_for_test().truncate(5);
    g.dirty_rows_for_test().push(1);
    assert!(
        fm.plan(&mut g, 0, VP, &palette()).is_none(),
        "nothing is drawn"
    );
    assert_eq!(
        g.dirty_rows(),
        [] as [u16; 0],
        "dirty_rows are drained all the same"
    );
    g.cells_vec_for_test()
        .resize(12, witty_protocol::DecodedCell::default());
    let seen = frame(&mut fm, &mut g);
    assert!(
        seen.full,
        "consistent again: a full rebuild at the same epoch"
    );
    assert_eq!(seen.rows, [0, 1, 2]);

    // Adversarial: a 0 by 0 grid, and a grid with no columns.
    let mut empty = GridView::new(0, 0);
    let mut fm = FrameMemory::new(device_slots());
    assert!(fm.plan(&mut empty, 0, VP, &palette()).is_none());
    let mut no_cols = GridView::new(0, 3);
    assert!(fm.plan(&mut no_cols, 0, VP, &palette()).is_none());
    assert_eq!(no_cols.dirty_rows(), [] as [u16; 0]);
}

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

#[test]
fn a_plan_never_settled_rebuilds_in_full() {
    let mut g = GridView::new(4, 3);
    let mut fm = drawn(&mut g);
    g.row_mut(1);
    let plan = fm.plan(&mut g, 0, VP, &palette()).expect("drawable");
    assert!(!plan.full);
    // The caller drops the plan: row 1 was never built and nothing settled.
    let seen = frame(&mut fm, &mut g);
    assert!(seen.full, "a missing settle forces a full rebuild");
    assert_eq!(seen.rows, [0, 1, 2]);
}

#[test]
fn only_a_frame_planned_since_the_last_check_and_not_settled_at_the_epoch_is_behind() {
    let mut g = GridView::new(4, 3);
    let mut fm = drawn(&mut g);
    assert!(!fm.take_behind(0), "settled at the epoch");
    assert!(!fm.take_behind(1), "not planned since the last check");

    // Planned and settled at 0, then the epoch moved on.
    frame(&mut fm, &mut g);
    assert!(fm.take_behind(1), "built before the epoch moved");

    // Planned, never settled.
    let _ = fm.plan(&mut g, 1, VP, &palette());
    assert!(fm.take_behind(1), "a plan without a settle");

    // A grid that draws nothing points at no rect.
    let mut empty = GridView::new(0, 0);
    assert!(fm.plan(&mut empty, 1, VP, &palette()).is_none());
    assert!(!fm.take_behind(1), "an empty grid is never behind");
}

#[test]
fn a_row_written_after_its_partial_rebuild_is_marked_again() {
    let mut g = GridView::new(4, 6);
    let mut fm = drawn(&mut g);
    g.row_mut(1);
    assert_eq!(partial(&mut fm, &mut g), [1], "first write");
    g.row_mut(1);
    assert_eq!(
        partial(&mut fm, &mut g),
        [1],
        "written again after the rebuild"
    );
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
