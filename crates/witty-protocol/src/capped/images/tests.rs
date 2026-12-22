use super::*;

fn pixel(format: ImageFormat, bytes: &[u8]) -> ImageSource {
    ImageSource {
        id: 1,
        width: 1,
        height: 1,
        format,
        compressed: false,
        animation: None,
        data: ImageBytes::try_new(Arc::from(bytes)).expect("within cap"),
    }
}

fn placement(source: u64) -> ImagePlacement {
    ImagePlacement {
        source,
        cols: 1,
        rows: 1,
        ..Default::default()
    }
}

#[test]
fn snapshot_limit_counts_all_sources_and_no_source_twice() {
    let bytes = vec![b'~'; MAX_IMAGE_BYTES];
    let a = pixel(ImageFormat::Sixel, &bytes);
    let b = ImageSource { id: 2, ..a.clone() };
    let c = ImageSource {
        id: 3,
        ..pixel(ImageFormat::Sixel, b"~")
    };
    let mut snapshot = ImageSnapshot {
        sources: [a.clone(), b.clone()].into(),
        placements: [placement(1), placement(2), placement(1)].into(),
    };
    assert!(snapshot.validate().is_ok());
    snapshot.sources = [a, b, c].into();
    snapshot.placements = [placement(1), placement(2), placement(3)].into();
    assert!(snapshot.validate().is_err());
    let over = postcard::to_allocvec(&snapshot).expect("frame");
    assert!(postcard::from_bytes::<ImageSnapshot>(&over).is_err());
}

#[test]
fn reject_mismatched_metadata_and_dangling_references() {
    let src = pixel(ImageFormat::Rgb, &[1, 2, 3]);
    let p = placement(1);
    assert!(validate(&[src.clone(), src.clone()], &[p]).is_err());
    assert!(validate(std::slice::from_ref(&src), &[placement(2)]).is_err());
    assert!(validate(std::slice::from_ref(&src), &[]).is_err());
    assert!(
        validate(
            std::slice::from_ref(&src),
            &[ImagePlacement {
                crop: Some([0, 0, 1, 2]),
                ..p
            }]
        )
        .is_err()
    );
    assert!(
        validate(
            std::slice::from_ref(&src),
            &[ImagePlacement {
                dest_px: Some([0, 1]),
                ..p
            }]
        )
        .is_err()
    );
    for invalid in [
        ImageSource {
            width: 4097,
            ..src.clone()
        },
        ImageSource {
            height: 2,
            ..src.clone()
        },
        ImageSource {
            id: 0,
            ..src.clone()
        },
        ImageSource {
            format: ImageFormat::Rgba,
            ..src
        },
        pixel(
            ImageFormat::Png,
            b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x01",
        ),
    ] {
        assert!(validate(&[invalid], &[p]).is_err());
    }
}

#[test]
fn indexed_sources_and_wrapped_png_lengths_are_bounded() {
    for (format, bytes) in [
        (ImageFormat::Indexed, &[248][..]),
        (ImageFormat::IndexedAlpha, &[249, 90][..]),
    ] {
        let p = placement(1);
        let source = pixel(format, bytes);
        assert!(validate(std::slice::from_ref(&source), &[p]).is_ok());
        assert!(validate(&[ImageSource { width: 2, ..source }], &[p]).is_err());
    }
    for (length, valid) in [(0_u32, false), (24, true), (16_777_217, false)] {
        let mut payload = length.to_be_bytes().to_vec();
        payload.extend_from_slice(&[0x78, 0x9c]);
        let mut source = pixel(ImageFormat::Png, &payload);
        source.compressed = true;
        assert_eq!(validate(&[source], &[placement(1)]).is_ok(), valid);
    }
}

fn movie() -> ImageSnapshot {
    let mut src = pixel(ImageFormat::Rgb, &[255, 0, 0]);
    src.animation = Some(Box::new(ImageAnimation {
        frames: [
            ImageFrame {
                node: 0,
                gap_ms: 50,
            },
            ImageFrame {
                node: 1,
                gap_ms: 40,
            },
        ]
        .into(),
        ops: [FrameOp {
            base: Some(0),
            background: 0,
            at: [0, 0],
            replace: true,
            source: FrameSource::Patch {
                width: 1,
                height: 1,
                format: ImageFormat::Rgb,
                compressed: false,
                data: ImageBytes::try_new(Arc::from([0, 255, 0])).unwrap(),
            },
        }]
        .into(),
        current: 0,
        state: 3,
        loops: 1,
        seek: 0,
        revision: 1,
    }));
    ImageSnapshot {
        sources: [src].into(),
        placements: [placement(1)].into(),
    }
}

#[test]
fn animation_snapshot_checks_every_reference_before_copying() {
    type Edit = fn(&mut ImageAnimation);
    let snapshot = movie();
    let bytes = postcard::to_allocvec(&snapshot).unwrap();
    assert_eq!(
        postcard::from_bytes::<ImageSnapshot>(&bytes).unwrap(),
        snapshot
    );
    let bad: [Edit; 9] = [
        |m| m.current = 2,
        |m| m.state = 0,
        |m| m.frames[1].node = 2,
        |m| m.frames = WireVec::default(),
        |m| m.ops[0].base = Some(1),
        |m| m.ops[0].at[0] = u32::MAX,
        |m| {
            m.ops[0].source = FrameSource::Copy {
                node: 1,
                rect: [0, 0, 1, 1],
            }
        },
        |m| {
            m.ops[0].source = FrameSource::Copy {
                node: 0,
                rect: [0, 1, 1, 1],
            }
        },
        |m| {
            m.ops[0].source = FrameSource::Copy {
                node: 0,
                rect: [0, 0, 0, 1],
            }
        },
    ];
    for (i, edit) in bad.into_iter().enumerate() {
        let mut snap = snapshot.clone();
        edit(snap.sources[0].animation.as_mut().unwrap());
        assert!(snap.validate().is_err(), "accepted case {i}");
        let bytes = postcard::to_allocvec(&snap).unwrap();
        assert!(
            postcard::from_bytes::<ImageSnapshot>(&bytes).is_err(),
            "decoded case {i}"
        );
    }
}

#[test]
fn animation_includes_patches_and_metadata_in_both_budgets() {
    let mut snap = movie();
    let src = &mut snap.sources[0];
    src.compressed = true;
    let room = MAX_IMAGE_BYTES - (32 + 2 * 8 + 64 + 3);
    src.data = ImageBytes::try_new(vec![1; room + 1].into()).unwrap();
    assert!(snap.validate().is_err());
    snap.sources[0].data = ImageBytes::try_new(vec![1; room].into()).unwrap();
    let mut other = snap.sources[0].clone();
    other.id = 2;
    snap.sources = [snap.sources[0].clone(), other].into();
    snap.placements = [placement(1), placement(2)].into();
    assert!(snap.validate().is_ok());
    let mut small = pixel(ImageFormat::Rgb, &[0; 3]);
    small.id = 3;
    snap.sources = [snap.sources[0].clone(), snap.sources[1].clone(), small].into();
    snap.placements = [placement(1), placement(2), placement(3)].into();
    assert!(snap.validate().is_err());
}
