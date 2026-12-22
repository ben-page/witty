use super::*;

fn pixel(format: ImageFormat, bytes: &[u8]) -> ImageSource {
    ImageSource {
        id: 1,
        width: 1,
        height: 1,
        format,
        compressed: false,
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
