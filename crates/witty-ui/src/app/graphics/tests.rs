use super::decode::decode;
use std::io::Write;
use witty_protocol::{ImageBytes, ImageFormat, ImageSource};

fn source(format: ImageFormat, bytes: &[u8]) -> ImageSource {
    ImageSource {
        id: 1,
        width: 1,
        height: 1,
        compressed: false,
        format,
        data: ImageBytes::try_new(bytes.into()).unwrap(),
    }
}

#[test]
fn packed_data_checks_lengths_and_premultiplies_alpha() {
    assert_eq!(
        decode(&source(ImageFormat::Rgb, &[255, 0, 0]))
            .unwrap()
            .pixels(),
        [egui::Color32::RED]
    );
    assert_eq!(
        decode(&source(ImageFormat::Rgba, &[255, 0, 0, 127]))
            .unwrap()
            .pixels(),
        [egui::Color32::from_rgba_unmultiplied(255, 0, 0, 127)]
    );
    for malformed in [&[1, 2][..], &[1, 2, 3, 4][..]] {
        assert!(decode(&source(ImageFormat::Rgb, malformed)).is_none());
    }
    let mut huge = source(ImageFormat::Rgb, &[255, 0, 0]);
    huge.width = u32::MAX;
    assert!(decode(&huge).is_none());
}

fn compressed(pixels: &[u8]) -> Vec<u8> {
    let mut zip = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zip.write_all(pixels).unwrap();
    zip.finish().unwrap()
}

#[test]
fn zlib_checks_output_size_and_end_of_stream() {
    let unpack = |bytes: &[u8]| {
        decode(&ImageSource {
            compressed: true,
            ..source(ImageFormat::Rgb, bytes)
        })
    };
    let mut bytes = compressed(&[0, 255, 0]);
    assert_eq!(unpack(&bytes).unwrap().pixels(), [egui::Color32::GREEN]);
    assert!(unpack(&bytes[..bytes.len() - 1]).is_none());
    bytes.push(0);
    assert!(unpack(&bytes).is_none());
    assert!(unpack(&compressed(&vec![0; 65_536])).is_none());
    assert!(unpack(&compressed(&[0])).is_none());
}

#[test]
fn encoded_pixels_must_match_the_announced_size_and_format() {
    for (wire, file) in [
        (ImageFormat::Png, image::ImageFormat::Png),
        (ImageFormat::Jpeg, image::ImageFormat::Jpeg),
    ] {
        let mut buf = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(1, 1, image::Rgb([255, 255, 255]))
            .write_to(&mut buf, file)
            .unwrap();
        let mut encoded = source(wire, buf.get_ref());
        assert_eq!(decode(&encoded).unwrap().pixels(), [egui::Color32::WHITE]);
        encoded.height = 2;
        assert!(decode(&encoded).is_none());
        assert!(decode(&source(wire, b"broken")).is_none());
    }
}

#[test]
fn text_repaints_keep_images_and_an_explicit_empty_snapshot_clears_them() {
    use witty_protocol::{ImagePlacement, ImageSnapshot, TermUpdate, WireVec};
    let mut view = crate::term_view::TermView::default();
    let mut u = TermUpdate::default();
    u.full = true;
    u.cols = 5;
    u.rows = 2;
    u.images = Some(Box::new(ImageSnapshot {
        sources: WireVec::cut(vec![source(ImageFormat::Rgb, &[255, 0, 0])]),
        placements: WireVec::cut(vec![ImagePlacement {
            source: 1,
            cols: 1,
            rows: 1,
            ..Default::default()
        }]),
    }));
    view.apply(&u);
    assert!(view.images.is_some());
    u.images = None;
    view.apply(&u);
    assert!(view.images.is_some());
    u.images = Some(Box::default());
    view.apply(&u);
    assert!(view.images.is_none());
}

#[test]
fn stale_results_never_upload_and_visible_textures_have_a_fixed_budget() {
    use std::sync::Arc;
    let mut graphics = super::Graphics::default();
    let ctx = egui::Context::default();
    let first = Arc::new(source(ImageFormat::Rgb, &[255, 0, 0]));
    let pixels = decode(&first);
    let stale = Arc::downgrade(&first);
    drop(first);
    graphics.finish(&ctx, stale, pixels);
    assert!(graphics.cache.is_empty());
    let live = Arc::new(source(ImageFormat::Rgb, &[0, 255, 0]));
    graphics.finish(&ctx, Arc::downgrade(&live), decode(&live));
    assert_eq!(graphics.bytes, 4);
    assert!(graphics.texture(&ctx, &live).is_some());
    assert!(!graphics.reserve(super::BUDGET));
    drop(live);
    graphics.begin(&ctx);
    assert_eq!(graphics.bytes, 0);
    assert!(graphics.cache.is_empty());
}

#[test]
fn a_visible_image_reaches_its_overview_preview() {
    use super::super::test_support::{FrameIn, shapes, term};
    use witty_protocol::{ImagePlacement, ImageSnapshot};
    let mut app = super::super::overview_tests::with_preview();
    let mut u = crate::mirror::test_views::update(1, 42);
    u.cols = 10;
    u.rows = 5;
    u.images = Some(Box::new(ImageSnapshot {
        sources: [source(ImageFormat::Rgb, &[255, 0, 0])].into(),
        placements: [ImagePlacement {
            source: 1,
            cols: 2,
            rows: 2,
            ..Default::default()
        }]
        .into(),
    }));
    app.mirror.term_mut(term(1)).unwrap().apply(&u);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let out = app.frame(FrameIn::idle());
        if let Some(tex) = app.graphics.cache.values().find_map(|e| e.texture.as_ref()) {
            let quads = shapes(&out)
                .into_iter()
                .filter(|s| matches!(s,egui::Shape::Mesh(m) if m.texture_id==tex.id()))
                .count();
            assert_eq!(quads, 1);
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "window worker did not deliver the image"
        );
        std::thread::yield_now();
    }
}

#[test]
fn opaque_sixel_fills_unset_pixels_only() {
    let mut s = source(ImageFormat::SixelOpaque, b"#1;2;100;0;0#1@");
    s.height = 6;
    let opaque = decode(&s).unwrap();
    assert_eq!(opaque.pixels()[0], egui::Color32::RED);
    assert_eq!(opaque.pixels()[1], egui::Color32::BLACK);
    s.format = ImageFormat::Sixel;
    assert_eq!(decode(&s).unwrap().pixels()[1], egui::Color32::TRANSPARENT);
}
