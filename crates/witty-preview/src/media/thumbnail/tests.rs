//! Small generated images exercise the same decoder for files and album artwork.

use super::*;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use std::io::{Cursor, Write};

fn picture(w: u32, h: u32, format: ImageFormat) -> Vec<u8> {
    let mut data = Cursor::new(Vec::new());
    let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(w, h, Rgba([220, 80, 30, 128])));
    image.write_to(&mut data, format).unwrap();
    data.into_inner()
}

#[test]
fn png_file_and_embedded_cover_share_scaling_and_opacity() {
    let png = picture(480, 240, ImageFormat::Png);
    let mut opened = tempfile::tempfile().unwrap();
    opened.write_all(&png).unwrap();
    let thumb = file(&mut opened, &mut None).unwrap();
    assert_eq!(thumb.size, [240, 120]);
    assert_eq!(thumb.rgba, [220, 80, 30, 128].repeat(240 * 120));
    assert_eq!(bytes(&png).unwrap().rgba, thumb.rgba);
}

#[test]
fn tall_jpeg_and_small_images_fit_without_stretching() {
    let jpeg = picture(120, 360, ImageFormat::Jpeg);
    let thumb = bytes(&jpeg).unwrap();
    assert_eq!(thumb.size, [60, 180]);
    assert_eq!(thumb.rgba.len(), 60 * 180 * 4);
    assert!(thumb.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    for size in [[1, 1], [239, 179], [240, 180], [241, 181]] {
        let data = picture(size[0], size[1], ImageFormat::Png);
        let thumb = bytes(&data).unwrap();
        assert_eq!(
            thumb.size,
            [size[0].min(240) as usize, size[1].min(180) as usize]
        );
    }
}

#[test]
fn image_limits_are_inclusive_even_when_a_dimension_product_would_wrap() {
    assert!(fits(10_000, 5000));
    assert!(!fits(10_001, 5000));
    assert!(!fits(0, 1));
    assert!(!fits(u32::MAX, u32::MAX));
    assert!(source_fits(64 * 1024 * 1024));
    assert!(!source_fits(64 * 1024 * 1024 + 1));
    let mut opened = tempfile::tempfile().unwrap();
    opened.write_all(&picture(2, 3, ImageFormat::Png)).unwrap();
    opened.set_len(64 * 1024 * 1024 + 1).unwrap();
    assert!(file(&mut opened, &mut None).is_none());
}

#[test]
fn malformed_art_or_a_late_decode_leaves_the_thumbnail_empty() {
    let png = picture(4, 3, ImageFormat::Png);
    for end in [0, 7, 24, 33, 40] {
        assert!(bytes(&png[..end]).is_none());
    }
    assert!(bytes(b"GIF89a").is_none());
    assert!(bytes(b"\xff\xd8\xff\xe0\x00\x01").is_none());
    let expired = std::time::Instant::now()
        .checked_sub(std::time::Duration::from_secs(3))
        .unwrap();
    assert!(decode(&png, expired, &mut None, CARD).is_none());
}

#[test]
fn jpeg_size_after_a_large_application_segment_survives_downscaling() {
    use crate::{FileReader, LocalFiles, PreviewCache};

    let jpeg = picture(300, 75, ImageFormat::Jpeg);
    // Keep APP0 at the start so signature sniffing still recognizes the file.
    let at = 4 + usize::from(u16::from_be_bytes([jpeg[4], jpeg[5]]));
    let mut wrapped = jpeg[..at].to_vec();
    wrapped.extend([0xff, 0xef, 0x20, 0x02]);
    wrapped.extend([0; 8192]);
    wrapped.extend(&jpeg[at..]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo");
    std::fs::write(&path, wrapped).unwrap();
    let card = LocalFiles
        .preview(&path, &mut PreviewCache::default())
        .unwrap()
        .unwrap();
    assert_eq!(card.thumbnail.as_ref().unwrap().size, [240, 60]);
    assert_eq!(card.dimensions, Some((300, 75)));
}

#[test]
fn image_previews_respect_texture_limits_and_verify_content() {
    use crate::{FileReader, LocalFiles};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("map.png");
    for format in [ImageFormat::Png, ImageFormat::Jpeg] {
        std::fs::write(&path, picture(600, 300, format)).unwrap();
        let panel = LocalFiles.image_preview(&path, 512).unwrap().unwrap();
        assert_eq!(panel.dimensions, (600, 300));
        assert_eq!(panel.pixels.size, [512, 256]);
        assert_eq!(
            LocalFiles
                .image_preview(&path, 1024)
                .unwrap()
                .unwrap()
                .pixels
                .size,
            [600, 300]
        );
        assert!(LocalFiles.image_preview(&path, 0).unwrap().is_none());
    }
    for data in [b"GIF89a".as_slice(), b"not an image", b"\x89PNG\r\n"] {
        std::fs::write(&path, data).unwrap();
        assert!(LocalFiles.image_preview(&path, 512).unwrap().is_none());
    }
}
