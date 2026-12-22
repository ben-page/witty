fn decode(s: &ImageSource) -> Option<egui::ColorImage> {
    super::decode::with_palette(s, None)
}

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
    graphics.finish(&ctx, stale, pixels, None);
    assert!(graphics.cache.is_empty());
    let live = Arc::new(source(ImageFormat::Rgb, &[0, 255, 0]));
    graphics.finish(&ctx, Arc::downgrade(&live), decode(&live), None);
    assert_eq!(graphics.bytes, 4);
    assert!(graphics.texture(&ctx, &live, None).is_some());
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

#[test]
fn the_overview_interleaves_images_with_grid_layers_at_the_kitty_boundaries() {
    use super::super::test_support::{term, term_view};
    let mut app = super::super::overview_tests::with_preview();
    app.add_term(term(1), term_view(10, 5, 0, 0));
    check_image_layers(app, term(1));
}

#[test]
fn scratch_interleaves_images_with_its_own_grid() {
    use super::super::test_support::{tabs, term, term_view, with_scratch};
    let mut app = super::super::ClientApp::for_test();
    app.show(with_scratch(tabs(&[(1, 1)], 0), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(2), term_view(10, 5, 0, 0));
    check_image_layers(app, term(2));
}

fn check_image_layers(mut app: super::super::ClientApp, id: witty_protocol::TerminalId) {
    use super::super::test_support::{FrameIn, shapes};
    use witty_protocol::{ImagePlacement, ImageSnapshot};
    let mut layer = witty_render::ImageLayer::default();
    layer.replace(&ImageSnapshot {
        sources: [source(ImageFormat::Rgb, &[255, 0, 0])].into(),
        placements: [0, i32::MIN / 2, i32::MIN / 2 - 1]
            .map(|z| ImagePlacement {
                source: 1,
                cols: 1,
                rows: 1,
                z,
                ..Default::default()
            })
            .into(),
    });
    app.mirror.term_mut(id).unwrap().images = Some(Box::new(layer));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let out = app.frame(FrameIn::idle());
        if let Some(tex) = app.graphics.cache.values().find_map(|e| e.texture.as_ref()) {
            let sequence: String = shapes(&out)
                .into_iter()
                .filter_map(|s| match s {
                    egui::Shape::Mesh(m) if m.texture_id == tex.id() => Some('I'),
                    egui::Shape::Callback(_) => Some('G'),
                    _ => None,
                })
                .collect();
            assert!(
                sequence.ends_with("GIGIGI"),
                "expected clear, image, backgrounds, image, text, image, got {sequence}"
            );
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "window must request the image"
        );
        std::thread::yield_now();
    }
}

#[test]
fn indexed_pixels_use_the_current_palette_and_per_pixel_alpha() {
    let mut palette = [witty_config::Rgb(0, 0, 0); 256];
    palette[249] = witty_config::Rgb(255, 64, 0);
    let s = source(ImageFormat::IndexedAlpha, &[249, 128]);
    let pixels = super::decode::with_palette(&s, Some(&palette)).unwrap();
    assert_eq!(
        pixels.pixels(),
        [egui::Color32::from_rgba_unmultiplied(255, 64, 0, 128)]
    );
    let mut s = source(ImageFormat::Indexed, &compressed(&[249]));
    s.compressed = true;
    palette[249] = witty_config::Rgb(0, 0, 255);
    assert_eq!(
        super::decode::with_palette(&s, Some(&palette))
            .unwrap()
            .pixels(),
        [egui::Color32::BLUE]
    );
    assert!(decode(&s).is_none());
}

#[test]
fn compressed_png_requires_the_declared_exact_stream_and_header() {
    let mut buf = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(1, 1, image::Rgb([255, 255, 255]))
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    let n = u32::try_from(buf.get_ref().len()).unwrap();
    for len in [n, n - 1, n + 1, u32::MAX] {
        let mut wire = len.to_be_bytes().to_vec();
        wire.extend(compressed(buf.get_ref()));
        let mut s = source(ImageFormat::Png, &wire);
        s.compressed = true;
        assert_eq!(decode(&s).is_some(), len == n);
        s.width = 2;
        assert!(decode(&s).is_none());
    }
}
