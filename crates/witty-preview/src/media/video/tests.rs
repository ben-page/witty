use super::*;
use std::io::Cursor;

fn atom(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    let size = u32::try_from(8 + body.len()).unwrap();
    [size.to_be_bytes().as_slice(), &kind, body].concat()
}

fn track(handler: [u8; 4], format: [u8; 4]) -> Vec<u8> {
    let mut sample = [0; 78];
    sample[24..28].copy_from_slice(&[7, 128, 4, 56]);
    let mut header = [0; 24];
    header[8..12].copy_from_slice(&handler);
    let mut description = vec![0, 0, 0, 0, 0, 0, 0, 1];
    description.extend(atom(format, &sample));
    let table = atom(*b"stbl", &atom(*b"stsd", &description));
    let media = [atom(*b"hdlr", &header), atom(*b"minf", &table)].concat();
    atom(*b"trak", &atom(*b"mdia", &media))
}

fn info(bytes: &[u8]) -> Details {
    inspect(Cursor::new(bytes), bytes.len() as u64)
}

fn movie(scale: u32, duration: u32) -> Vec<u8> {
    let mut header = [0; 100];
    header[12..16].copy_from_slice(&scale.to_be_bytes());
    header[16..20].copy_from_slice(&duration.to_be_bytes());
    atom(
        *b"moov",
        &[
            atom(*b"mvhd", &header),
            track(*b"soun", *b"mp4a"),
            track(*b"vide", *b"avc1"),
        ]
        .concat(),
    )
}

#[test]
fn duration_and_first_video_after_audio_and_media_data() {
    let mut file = atom(*b"mdat", &[0; 128]);
    file.extend(movie(1000, 2345));
    assert_eq!(
        info(&file),
        Details {
            duration: Some(Duration::from_millis(2345)),
            video: Some((*b"avc1", 1920, 1080)),
        }
    );
}

#[test]
fn extended_size_and_long_duration() {
    let mut header = [0; 112];
    header[0] = 1;
    header[20..24].copy_from_slice(&2_u32.to_be_bytes());
    header[24..32].copy_from_slice(&9_000_000_001_u64.to_be_bytes());
    let mut file = b"\0\0\0\x01moov".to_vec();
    file.extend(136_u64.to_be_bytes());
    file.extend(atom(*b"mvhd", &header));
    assert_eq!(
        info(&file).duration,
        Some(Duration::new(4_500_000_000, 500_000_000))
    );
}

#[test]
fn bad_time_does_not_hide_the_video() {
    for bytes in [movie(0, 2), movie(2, u32::MAX)] {
        let got = info(&bytes);
        assert!(got.duration.is_none());
        assert_eq!(got.video, Some((*b"avc1", 1920, 1080)));
    }
}

#[test]
fn malformed_sizes_cannot_escape_their_box() {
    let valid = movie(1, 2);
    for end in 0..valid.len() {
        assert_eq!(info(&valid[..end]), Details::default());
    }
    let mut overflow = atom(*b"free", &[]);
    overflow.extend(b"\0\0\0\x01moov");
    overflow.extend(u64::MAX.to_be_bytes());
    overflow.extend(valid);
    assert_eq!(info(&overflow), Details::default());
    let mut small = track(*b"vide", *b"avc1");
    small[8..12].copy_from_slice(&9_u32.to_be_bytes());
    assert_eq!(info(&atom(*b"moov", &small)), Details::default());
}

#[test]
fn scanning_stops_after_a_bounded_number_of_headers() {
    let mut bytes = atom(*b"free", &[]).repeat(4096);
    bytes.extend(movie(1, 2));
    assert_eq!(info(&bytes), Details::default());
}

#[test]
fn local_preview_includes_movie_details() {
    use crate::{FileReader, LocalFiles, PreviewCache};
    let dir = tempfile::tempdir().unwrap();
    for brand in [b"mp42", b"qt  "] {
        let path = dir.path().join(std::str::from_utf8(brand).unwrap().trim());
        let mut file = atom(
            *b"ftyp",
            &[brand.as_slice(), &[0; 4], brand, b"isom"].concat(),
        );
        file.extend(movie(30, 45));
        std::fs::write(&path, file).unwrap();
        let preview = LocalFiles
            .preview(&path, &mut PreviewCache::default())
            .unwrap()
            .unwrap();
        assert_eq!(preview.duration, Some(Duration::from_millis(1500)));
        assert_eq!(preview.dimensions, Some((1920, 1080)));
        assert_eq!(preview.codec.as_deref(), Some("avc1"));
        assert!(preview.thumbnail.is_none());
    }
}
