use super::*;
use egui::{pos2, vec2};
use witty_protocol::{ImageBytes, ImageFormat, WireVec};

fn snapshot() -> ImageSnapshot {
    let source = ImageSource {
        animation: None,
        id: 1,
        width: 2,
        height: 1,
        compressed: false,
        format: ImageFormat::Rgb,
        data: ImageBytes::try_new([255, 0, 0, 0, 255, 0].as_slice().into()).unwrap(),
    };
    let place = ImagePlacement {
        source: 1,
        row: -1,
        col: 1,
        cols: 3,
        rows: 2,
        offset: [2, 0],
        crop: Some([1, 0, 1, 1]),
        ..Default::default()
    };
    ImageSnapshot {
        sources: WireVec::cut(vec![source]),
        placements: WireVec::cut(vec![place, ImagePlacement { z: -1, ..place }]),
    }
}

#[test]
fn scrolling_keeps_the_same_raster_until_cleared_and_draws_lower_layers_first() {
    let mut layer = ImageLayer::default();
    layer.replace(&snapshot());
    let first = layer.sources[&1].clone();
    layer.replace(&snapshot());
    assert!(Arc::ptr_eq(&first, &layer.sources[&1]));
    assert_eq!(layer.placements[0].z, -1);
    layer.replace(&ImageSnapshot::default());
    assert!(layer.sources.is_empty() && layer.placements.is_empty());
    layer.replace(&snapshot());
    assert!(!Arc::ptr_eq(&first, &layer.sources[&1]));
}

#[test]
fn crop_in_source_pixels_and_offset_in_device_pixels_keep_the_offscreen_origin() {
    let s = snapshot();
    let (dest, uv) = rectangles(
        &s.placements[0],
        &s.sources[0],
        pos2(10., 20.),
        vec2(16., 32.),
        2.,
    );
    assert_eq!(dest, Rect::from_min_max(pos2(19., 4.), pos2(42., 36.)));
    assert_eq!(uv, Rect::from_min_max(pos2(0.5, 0.), pos2(1., 1.)));
}

#[test]
fn native_size_keeps_subcell_images_from_stretching() {
    let s = snapshot();
    let p = ImagePlacement {
        cols: 1,
        rows: 1,
        dest_px: Some([1, 6]),
        ..Default::default()
    };
    let (dest, _) = rectangles(&p, &s.sources[0], pos2(0., 0.), vec2(8., 16.), 2.);
    assert_eq!(dest.size(), vec2(0.5, 3.));
}

#[test]
fn animation_edits_refresh_only_the_changed_raster() {
    use witty_protocol::{ImageAnimation, ImageFrame};
    let mut layer = ImageLayer::default();
    let identity = layer.identity();
    let mut snap = snapshot();
    layer.replace(&snap);
    let first = layer.sources[&1].clone();
    snap.sources[0].animation = Some(Box::new(ImageAnimation {
        frames: [ImageFrame {
            node: 0,
            gap_ms: 50,
        }]
        .into(),
        ops: WireVec::default(),
        current: 0,
        state: 1,
        loops: 1,
        seek: 0,
        revision: 1,
    }));
    layer.replace(&snap);
    let second = layer.sources[&1].clone();
    assert!(!Arc::ptr_eq(&first, &second));
    layer.replace(&snap);
    assert!(Arc::ptr_eq(&layer.sources[&1], &second));
    snap.sources[0].animation.as_mut().unwrap().revision += 1;
    layer.replace(&snap);
    assert!(!Arc::ptr_eq(&layer.sources[&1], &second));
    assert!(identity.ptr_eq(&layer.identity()));
    assert!(!identity.ptr_eq(&ImageLayer::default().identity()));
    drop(layer);
    assert!(identity.upgrade().is_none());
}
