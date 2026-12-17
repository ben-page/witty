use super::*;
use std::sync::Arc;
use std::time::Instant;

fn frame(w: u32, h: u32, stride: u32, fill: u8) -> Frame {
    Frame {
        width: w,
        height: h,
        stride,
        data: vec![fill; (stride * h) as usize].into(),
        captured_at: Instant::now(),
    }
}

fn set_px(frame: &mut Frame, x: u32, y: u32, value: u8) {
    let i = (y * frame.stride + x * 4) as usize;
    Arc::make_mut(&mut frame.data)[i..i + 4].fill(value);
}

#[test]
fn identical_frames_have_no_diff() {
    let a = frame(16, 16, 64, 0);
    let b = frame(16, 16, 64, 0);
    assert_eq!(diff_bbox(&a, &b), None);
}

#[test]
fn single_pixel_change_gives_1x1_box() {
    let a = frame(16, 16, 64, 0);
    let mut b = frame(16, 16, 64, 0);
    set_px(&mut b, 5, 7, 9);
    assert_eq!(
        diff_bbox(&a, &b),
        Some(Region {
            x: 5,
            y: 7,
            w: 1,
            h: 1
        })
    );
}

#[test]
fn two_changes_give_enclosing_box() {
    let a = frame(16, 16, 64, 0);
    let mut b = frame(16, 16, 64, 0);
    set_px(&mut b, 2, 3, 9);
    set_px(&mut b, 10, 4, 9);
    assert_eq!(
        diff_bbox(&a, &b),
        Some(Region {
            x: 2,
            y: 3,
            w: 9,
            h: 2
        })
    );
}

#[test]
fn two_changes_in_one_row_give_the_whole_span() {
    let a = frame(16, 16, 64, 0);
    let mut b = frame(16, 16, 64, 0);
    set_px(&mut b, 2, 3, 9);
    set_px(&mut b, 10, 3, 9);
    assert_eq!(
        diff_bbox(&a, &b),
        Some(Region {
            x: 2,
            y: 3,
            w: 9,
            h: 1
        })
    );
}

#[test]
fn diff_respects_stride_padding() {
    let a = frame(4, 4, 32, 0);
    let mut b = frame(4, 4, 32, 0);
    // Padding bytes (x >= 4 pixels) in row 1.
    let i = (32 + 16) as usize;
    Arc::make_mut(&mut b.data)[i..i + 16].fill(7);
    assert_eq!(diff_bbox(&a, &b), None);
    set_px(&mut b, 3, 1, 9);
    assert_eq!(
        diff_bbox(&a, &b),
        Some(Region {
            x: 3,
            y: 1,
            w: 1,
            h: 1
        })
    );
}

#[test]
fn region_differs_only_inside_region() {
    let a = frame(16, 16, 64, 0);
    let mut b = frame(16, 16, 64, 0);
    set_px(&mut b, 0, 0, 9);
    assert!(!region_differs(
        &a,
        &b,
        Region {
            x: 5,
            y: 5,
            w: 2,
            h: 2
        }
    ));
    assert!(region_differs(
        &a,
        &b,
        Region {
            x: 0,
            y: 0,
            w: 1,
            h: 1
        }
    ));
}

#[test]
fn size_mismatch_is_treated_as_change() {
    let a = frame(16, 16, 64, 0);
    let b = frame(8, 16, 32, 0);
    assert_eq!(diff_bbox(&a, &b), None);
    assert!(region_differs(
        &a,
        &b,
        Region {
            x: 0,
            y: 0,
            w: 1,
            h: 1
        }
    ));
}

#[test]
fn region_displays_size_and_position() {
    let r = Region {
        x: 5,
        y: 40,
        w: 28,
        h: 34,
    };
    assert_eq!(r.to_string(), "28x34 at (5, 40)");
}

#[test]
fn region_overlap_and_union() {
    let a = Region {
        x: 0,
        y: 0,
        w: 4,
        h: 4,
    };
    let b = Region {
        x: 3,
        y: 3,
        w: 4,
        h: 4,
    };
    let c = Region {
        x: 4,
        y: 0,
        w: 2,
        h: 2,
    };
    assert!(a.overlaps(&b));
    assert!(!a.overlaps(&c));
    assert_eq!(
        a.union(&b),
        Region {
            x: 0,
            y: 0,
            w: 7,
            h: 7
        }
    );
    assert_eq!(a.area(), 16);
}

#[test]
fn malformed_stride_is_treated_as_change() {
    let a = frame(4, 4, 16, 0);
    let b = frame(4, 4, 8, 0); // stride < width * 4
    let r = Region {
        x: 0,
        y: 0,
        w: 4,
        h: 4,
    };
    assert_eq!(diff_bbox(&a, &b), None);
    assert!(region_differs(&a, &b, r));
    assert!(region_differs(&b, &a, r));
}

#[test]
fn short_data_is_treated_as_change() {
    let a = frame(4, 4, 16, 0);
    let mut b = frame(4, 4, 16, 0);
    b.data = Arc::from(&b.data[..63]);
    let r = Region {
        x: 0,
        y: 0,
        w: 4,
        h: 4,
    };
    assert_eq!(diff_bbox(&a, &b), None);
    assert!(region_differs(&a, &b, r));
    assert!(region_differs(&b, &a, r));
}

#[test]
fn last_row_without_trailing_padding_is_well_formed() {
    let a = frame(4, 4, 32, 0);
    let mut b = frame(4, 4, 32, 0);
    b.data = Arc::from(&b.data[..3 * 32 + 16]);
    assert_eq!(diff_bbox(&a, &b), None);
    assert!(!region_differs(
        &a,
        &b,
        Region {
            x: 0,
            y: 0,
            w: 4,
            h: 4
        }
    ));
}

#[test]
fn region_partly_outside_is_clamped() {
    let a = frame(8, 8, 32, 0);
    let mut b = frame(8, 8, 32, 0);
    set_px(&mut b, 7, 7, 9);
    assert!(region_differs(
        &a,
        &b,
        Region {
            x: 6,
            y: 6,
            w: 100,
            h: 100
        }
    ));
    assert!(!region_differs(
        &a,
        &b,
        Region {
            x: 6,
            y: 6,
            w: 1,
            h: 100
        }
    ));
}

#[test]
fn region_fully_outside_never_differs() {
    let a = frame(8, 8, 32, 0);
    let mut b = frame(8, 8, 32, 0);
    set_px(&mut b, 7, 7, 9);
    assert!(!region_differs(
        &a,
        &b,
        Region {
            x: 8,
            y: 0,
            w: 4,
            h: 4
        }
    ));
    assert!(!region_differs(
        &a,
        &b,
        Region {
            x: 0,
            y: 50,
            w: 4,
            h: 4
        }
    ));
    assert!(!region_differs(
        &a,
        &b,
        Region {
            x: u32::MAX,
            y: u32::MAX,
            w: u32::MAX,
            h: u32::MAX
        }
    ));
}

#[test]
fn zero_size_region_never_differs() {
    let a = frame(8, 8, 32, 0);
    let b = frame(8, 8, 32, 5);
    assert!(!region_differs(
        &a,
        &b,
        Region {
            x: 2,
            y: 2,
            w: 0,
            h: 3
        }
    ));
    assert!(!region_differs(
        &a,
        &b,
        Region {
            x: 2,
            y: 2,
            w: 3,
            h: 0
        }
    ));
}

#[test]
fn same_size_different_stride_compares_equal() {
    let a = frame(4, 4, 16, 0);
    let b = frame(4, 4, 32, 0);
    assert_eq!(diff_bbox(&a, &b), None);
    assert!(!region_differs(
        &a,
        &b,
        Region {
            x: 0,
            y: 0,
            w: 4,
            h: 4
        }
    ));
    let mut c = frame(4, 4, 32, 0);
    set_px(&mut c, 2, 1, 9);
    assert_eq!(
        diff_bbox(&a, &c),
        Some(Region {
            x: 2,
            y: 1,
            w: 1,
            h: 1
        })
    );
}

#[test]
fn union_saturates_at_the_edge() {
    let a = Region {
        x: u32::MAX - 1,
        y: 0,
        w: 5,
        h: 1,
    };
    let b = Region {
        x: 0,
        y: 0,
        w: 1,
        h: 1,
    };
    assert_eq!(
        a.union(&b),
        Region {
            x: 0,
            y: 0,
            w: u32::MAX,
            h: 1,
        }
    );
}

#[test]
fn a_zero_area_region_overlaps_nothing() {
    let big = Region {
        x: 0,
        y: 0,
        w: 10,
        h: 10,
    };
    for empty in [
        Region {
            x: 5,
            y: 5,
            w: 0,
            h: 3,
        },
        Region {
            x: 5,
            y: 5,
            w: 3,
            h: 0,
        },
    ] {
        assert!(!empty.overlaps(&big), "{empty} overlapped");
        assert!(!big.overlaps(&empty), "{empty} overlapped");
    }
}
