use super::*;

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
