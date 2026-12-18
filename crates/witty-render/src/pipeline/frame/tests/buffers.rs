use super::*;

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
