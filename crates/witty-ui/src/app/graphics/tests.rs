fn decode(s: &ImageSource) -> Option<egui::ColorImage> {
    super::decode::with_palette(s, None)
}

use std::io::Write;
use witty_protocol::{ImageBytes, ImageFormat, ImageSource};

fn source(format: ImageFormat, bytes: &[u8]) -> ImageSource {
    ImageSource {
        animation: None,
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
    let stale = super::Pending::new(super::Key::still(&first), &first, 0, None);
    drop(first);
    graphics.finish(&ctx, stale, pixels);
    assert!(graphics.cache.is_empty());
    let live = Arc::new(source(ImageFormat::Rgb, &[0, 255, 0]));
    graphics.finish(
        &ctx,
        super::Pending::new(super::Key::still(&live), &live, 0, None),
        decode(&live),
    );
    assert_eq!(graphics.bytes, 4);
    let target = graphics.target(&ctx, &live, None).unwrap();
    assert!(graphics.texture(&ctx, &live, target, None).is_some());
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

#[test]
fn the_next_visible_request_rotates_between_static_and_animated_sources() {
    use super::{Graphics, Key, Pending};
    use std::sync::Arc;
    let mut graphics = Graphics::default();
    let image = Arc::new(source(ImageFormat::Rgb, &[0, 255, 0]));
    let order = [Key::Still(1), Key::Moving(1, 7), Key::Moving(2, 7)];
    for expected in order.into_iter().cycle().take(6) {
        for key in order.into_iter().rev() {
            if graphics.preferred(key) {
                graphics.pending = Some(Pending::new(key, &image, 0, None));
            }
        }
        let chosen = graphics.pending.take().unwrap().key;
        assert_eq!(chosen, expected);
        graphics.previous = Some(chosen);
    }
}

#[test]
fn an_animation_keeps_its_previous_pixels_while_waiting_for_a_fair_turn() {
    use super::{FRAME_INTERVAL, Graphics, Pending};
    use std::sync::Arc;
    let ctx = egui::Context::default();
    let owner = Arc::new(());
    let mut image = source(ImageFormat::Rgb, &[255, 0, 0]);
    image.animation = Some(Box::new(witty_protocol::ImageAnimation {
        frames: [
            witty_protocol::ImageFrame {
                node: 0,
                gap_ms: 40,
            },
            witty_protocol::ImageFrame {
                node: 1,
                gap_ms: 40,
            },
        ]
        .into(),
        ops: [witty_protocol::FrameOp {
            base: None,
            background: 0,
            at: [0, 0],
            replace: true,
            source: witty_protocol::FrameSource::Copy {
                node: 0,
                rect: [0, 0, 1, 1],
            },
        }]
        .into(),
        state: 3,
        current: 0,
        loops: 1,
        seek: 0,
        revision: 1,
    }));
    let image = Arc::new(image);
    let mut graphics = Graphics::default();
    let at = |g: &mut Graphics, image: &Arc<ImageSource>| {
        let target = g.target(&ctx, image, Some(Arc::downgrade(&owner))).unwrap();
        g.texture(&ctx, image, target, None)
    };
    assert!(at(&mut graphics, &image).is_none());
    let first = graphics.pending.take().unwrap();
    graphics.finish(&ctx, first, decode(&image));
    let original = at(&mut graphics, &image).unwrap();
    let mut updated = (*image).clone();
    let controls = updated.animation.as_mut().unwrap();
    controls.state = 1;
    controls.current = 1;
    controls.seek += 1;
    controls.revision += 1;
    let next = Arc::new(updated);
    drop(image);
    graphics.pass += 1;
    graphics.pinned = 0;
    assert_eq!(at(&mut graphics, &next), Some(original));
    assert!(graphics.pending.is_none());
    graphics.now = FRAME_INTERVAL;
    graphics.pass += 1;
    graphics.pinned = 0;
    assert_eq!(at(&mut graphics, &next), Some(original));
    let Pending { node, key, .. } = graphics.pending.take().unwrap();
    assert_eq!(node, 1);
    graphics.pass += 1;
    graphics.pinned = 0;
    graphics.finish(
        &ctx,
        Pending::new(key, &next, 1, None),
        super::compose::compose(&next, 1, None),
    );
    assert_eq!(graphics.bytes, 4);
    assert_eq!(at(&mut graphics, &next), Some(original));
    graphics.pass += 1;
    graphics.pinned = 0;
    graphics.finish(&ctx, Pending::new(key, &next, 1, None), None);
    assert_eq!(graphics.bytes, 4);
    assert_eq!(at(&mut graphics, &next), Some(original));
    drop(owner);
    graphics.begin(&ctx);
    assert_eq!(graphics.bytes, 0);
    assert!(graphics.players.is_empty());
}

#[test]
fn a_snapshot_keeps_the_animation_frame_and_palette_shown() {
    use std::time::Duration;
    use witty_protocol::{
        FrameOp, FrameSource, ImageAnimation, ImageFrame, ImagePlacement, ImageSnapshot, WireVec,
    };
    let mut moving = source(ImageFormat::Rgb, &[255, 0, 0]);
    let frame = |node| ImageFrame { node, gap_ms: 40 };
    moving.animation = Some(Box::new(ImageAnimation {
        frames: [frame(0), frame(1)].into(),
        ops: [FrameOp {
            base: None,
            background: 0,
            at: [0, 0],
            replace: true,
            source: FrameSource::Patch {
                width: 1,
                height: 1,
                format: ImageFormat::Rgb,
                compressed: false,
                data: ImageBytes::try_new([0, 0, 255].as_slice().into()).unwrap(),
            },
        }]
        .into(),
        state: 3,
        current: 0,
        loops: 1,
        seek: 0,
        revision: 1,
    }));
    let mut indexed = source(ImageFormat::Indexed, &[1]);
    indexed.id = 2;
    let place = |source, col| ImagePlacement {
        source,
        col,
        cols: 1,
        rows: 1,
        ..Default::default()
    };
    let mut view = crate::term_view::TermView::default();
    let layer = view.images.insert(Box::default());
    layer.replace(&ImageSnapshot {
        sources: WireVec::cut(vec![moving, indexed]),
        placements: WireVec::cut(vec![place(1, 0), place(2, 1)]),
    });
    let at = |x| {
        let layer = view.images.as_deref().unwrap();
        let pos = egui::pos2(x, 0.5);
        std::sync::Arc::clone(layer.at(pos, egui::Pos2::ZERO, (1., 1.), 1.).unwrap())
    };
    let scheme = witty_config::scheme("crisp-dark").unwrap();
    let chrome = crate::chrome::chrome_colors(&scheme);
    let shown = super::ImageView {
        view: &view,
        scheme: &scheme,
        chrome: &chrome,
    };
    let ctx = egui::Context::default();
    let mut graphics = super::Graphics::default();
    let owner = || Some(view.images.as_deref().unwrap().identity());
    graphics.target(&ctx, &at(0.5), owner());
    let first = graphics.snapshot(&shown, &at(0.5));
    graphics.now = Duration::from_millis(60);
    graphics.pass += 1;
    graphics.target(&ctx, &at(0.5), owner());
    let second = graphics.snapshot(&shown, &at(0.5));
    assert_eq!(first.decode().unwrap().pixels(), [egui::Color32::RED]);
    assert_eq!(second.decode().unwrap().pixels(), [egui::Color32::BLUE]);
    assert!(!first.same(&second) && second.same(&second.clone()));

    let witty_config::Rgb(r, g, b) = shown.palette()[1];
    let still = graphics.snapshot(&shown, &at(1.5));
    let want = egui::Color32::from_rgb(r, g, b);
    assert_eq!(still.decode().unwrap().pixels(), [want]);
}
