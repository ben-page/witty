//! Synthetic MPEG-1 Layer III frames, with optional ID3v2.3 tags.
use std::sync::Arc;
use std::time::Duration;

use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

use crate::{FileKind, FileReader, LocalFiles, MediaPreview, PreviewCache};

fn image() -> Vec<u8> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&[64, 128, 192, 255, 0, 0], 2, 1, ExtendedColorType::Rgb8)
        .unwrap();
    bytes
}

fn tag(id: [u8; 4], value: &[u8]) -> Vec<u8> {
    let len = u32::try_from(value.len()).unwrap().to_be_bytes();
    [id.as_slice(), &len, &[0, 0], value].concat()
}

fn mp3(cover: Option<&[u8]>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(cover) = cover {
        let mut fields = tag(*b"TIT2", b"\0A title");
        fields.extend(tag(*b"TPE1", b"\0An artist"));
        fields.extend(tag(
            *b"APIC",
            &[b"\0image/png\0\x03\0".as_slice(), cover].concat(),
        ));
        bytes.extend(b"ID3\x03\0\0");
        for shift in [21, 14, 7, 0] {
            bytes.push(u8::try_from((fields.len() >> shift) & 127).unwrap());
        }
        bytes.extend(fields);
    }
    // Each 417-byte frame is 1152 samples at 44.1 kHz, 128 kb/s.
    let mut frame = [0u8; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x64]);
    bytes.extend(frame.repeat(40));
    bytes
}

fn preview(bytes: &[u8]) -> Arc<MediaPreview> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.txt");
    std::fs::write(&path, bytes).unwrap();
    let info = LocalFiles
        .preview(&path, &mut PreviewCache::default())
        .unwrap()
        .unwrap();
    assert_eq!(info.facts.kind, FileKind::Audio);
    assert_eq!(info.bytes, bytes.len() as u64);
    info
}

#[test]
fn mp3_has_properties_with_or_without_tags() {
    for bytes in [mp3(None), mp3(Some(&image()))] {
        let info = preview(&bytes);
        assert_eq!(info.codec.as_deref(), Some("MP3"));
        assert_eq!(info.sample_rate, Some(44100));
        assert_eq!(info.bitrate, Some(128));
        assert!(
            info.duration.unwrap().abs_diff(Duration::from_secs(1)) < Duration::from_millis(100)
        );
    }
    let info = preview(&mp3(None));
    assert!(info.artist.is_none() && info.title.is_none() && info.thumbnail.is_none());
}

#[test]
fn picture_is_embedded_and_bounded() {
    let info = preview(&mp3(Some(&image())));
    assert_eq!(info.title.as_deref(), Some("A title"));
    assert_eq!(info.artist.as_deref(), Some("An artist"));
    assert_eq!(info.thumbnail.as_ref().unwrap().size, [2, 1]);
    assert_eq!(
        &info.thumbnail.as_ref().unwrap().rgba[..4],
        &[64, 128, 192, 255]
    );
    for cover in [b"not an image".to_vec(), vec![0; 4 * 1024 * 1024 + 1]] {
        let info = preview(&mp3(Some(&cover)));
        assert!(info.thumbnail.is_none());
    }
}

#[test]
fn corrupt_or_truncated_tags_keep_file_details() {
    let mut bytes = mp3(Some(&image()));
    for n in [10, 15, 36] {
        assert!(preview(&bytes[..n]).thumbnail.is_none());
    }
    bytes[6..10].fill(127);
    assert!(preview(&bytes).thumbnail.is_none());
}

#[test]
fn a_local_png_supplies_the_same_pixels_as_embedded_art() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("image.txt");
    std::fs::write(&path, image()).unwrap();
    let info = LocalFiles
        .preview(&path, &mut PreviewCache::default())
        .unwrap()
        .unwrap();
    assert_eq!(info.dimensions, Some((2, 1)));
    assert_eq!(info.thumbnail.as_ref().unwrap().size, [2, 1]);
}

#[test]
fn repeated_reads_and_seeks_share_one_budget_and_deadline() {
    use std::io::{Cursor, Read, Seek};
    use std::time::Instant;
    let mut input = super::Headers {
        source: Cursor::new([4, 5, 6]),
        started: Instant::now(),
        bytes: 3,
        operations: 4,
    };
    input.read_exact(&mut [0; 2]).unwrap();
    input.rewind().unwrap();
    assert_eq!(input.read(&mut [0; 2]).unwrap(), 1);
    assert!(input.read(&mut [0; 1]).is_err());
    assert!(input.rewind().is_err());
    input.operations = 4;
    input.bytes = 3;
    input.started = Instant::now().checked_sub(super::TIMEOUT).unwrap();
    assert!(input.read(&mut [0; 1]).is_err());
    assert!(input.rewind().is_err());
}
