//! Read image dimensions from the sniff buffer alone. Even a file too
//! large to decode gets a useful card if its header fits in that buffer.

pub(super) fn dimensions(mime: &str, bytes: &[u8]) -> Option<(u32, u32)> {
    let size = match mime {
        "image/png" if bytes.get(12..16)? == b"IHDR" => (
            u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?),
            u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?),
        ),
        "image/gif" => (
            u16::from_le_bytes(bytes.get(6..8)?.try_into().ok()?).into(),
            u16::from_le_bytes(bytes.get(8..10)?.try_into().ok()?).into(),
        ),
        "image/jpeg" => jpeg(bytes)?,
        _ => return None,
    };
    (size.0 > 0 && size.1 > 0).then_some(size)
}

fn jpeg(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut rest = bytes.strip_prefix(&[0xff, 0xd8])?;
    // Each segment length includes its length field but excludes the marker.
    while let [0xff, code, segment @ ..] = rest {
        let len = usize::from(u16::from_be_bytes(segment.get(..2)?.try_into().ok()?));
        let body = segment.get(2..len)?;
        match code {
            0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                let [_, h1, h2, w1, w2, ..] = *body else {
                    return None;
                };
                return Some((
                    u16::from_be_bytes([w1, w2]).into(),
                    u16::from_be_bytes([h1, h2]).into(),
                ));
            }
            0xda | 0xd9 => return None,
            _ => rest = segment.get(len..)?,
        }
    }
    None
}

#[test]
fn image_headers_are_bounded_and_tolerate_truncation() {
    for (kind, bytes) in [
        (
            "image/jpeg",
            &b"\xff\xd8\xff\xe1\0\x06ABCD\xff\xc0\0\x0b\x08\0\x10\0\x20\x01\x01\x11\0"[..],
        ),
        ("image/gif", &b"GIF89a\x20\0\x10\0"[..]),
    ] {
        for i in 0..8 {
            assert_eq!(dimensions(kind, &bytes[..i]), None);
        }
        assert_eq!(dimensions(kind, bytes), Some((32, 16)));
    }
    assert_eq!(dimensions("image/jpeg", b"\xff\xd8\xff\xe1\0\0"), None);
}
