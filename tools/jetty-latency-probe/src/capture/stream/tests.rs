use pw::spa::pod::deserialize::PodDeserializer;
use pw::spa::pod::{ChoiceValue, Value};
use pw::spa::utils::{Choice, ChoiceEnum, Fraction};

use super::*;

fn chunk(offset: u32, size: u32, stride: i32) -> ChunkInfo {
    ChunkInfo {
        offset,
        size,
        stride,
    }
}

#[test]
fn copies_exactly_stride_times_height() {
    let map = vec![1u8; 100];
    let (bytes, stride) = frame_bytes(&map, &chunk(0, 100, 12), 2, 3).unwrap();
    assert_eq!((bytes.len(), stride), (36, 12));
}

#[test]
fn honours_chunk_offset() {
    let mut map = vec![0u8; 40];
    map[8..40].fill(9);
    let (bytes, _) = frame_bytes(&map, &chunk(8, 32, 8), 2, 4).unwrap();
    assert_eq!(bytes, &[9u8; 32][..]);
}

#[test]
fn unset_stride_means_tightly_packed() {
    let map = vec![0u8; 24];
    assert_eq!(frame_bytes(&map, &chunk(0, 24, 0), 2, 3).unwrap().1, 8);
    assert_eq!(frame_bytes(&map, &chunk(0, 24, -8), 2, 3).unwrap().1, 8);
}

#[test]
fn last_row_may_omit_padding() {
    // 3 rows, stride 12, row 8: needs 2*12+8 = 32 bytes, not 36.
    let map = vec![0u8; 32];
    let (bytes, _) = frame_bytes(&map, &chunk(0, 32, 12), 2, 3).unwrap();
    assert_eq!(bytes.len(), 32);
}

#[test]
fn skips_buffers_that_cannot_hold_a_frame() {
    let map = vec![0u8; 64];
    // truncated by the chunk size
    assert!(frame_bytes(&map, &chunk(0, 20, 8), 2, 3).is_none());
    // offset past the mapping
    assert!(frame_bytes(&map, &chunk(100, 8, 8), 1, 1).is_none());
    // chunk size beyond the mapping is clamped, then too short
    assert!(frame_bytes(&map, &chunk(48, 1000, 8), 2, 3).is_none());
    // stride narrower than a row
    assert!(frame_bytes(&map, &chunk(0, 64, 4), 2, 3).is_none());
    // empty chunk or empty frame
    assert!(frame_bytes(&map, &chunk(0, 0, 8), 2, 3).is_none());
    assert!(frame_bytes(&map, &chunk(0, 64, 8), 0, 3).is_none());
}

/// The `Choice<Fraction>` range of property `key` in the `EnumFormat` pod.
fn fraction_range(key: FormatProperties) -> (Fraction, Fraction, Fraction) {
    let bytes = enum_format_pod().unwrap();
    let (_, value) = PodDeserializer::deserialize_any_from(&bytes).unwrap();
    let Value::Object(obj) = value else {
        panic!("not an object: {value:?}")
    };
    let prop = obj
        .properties
        .iter()
        .find(|p| p.key == key.as_raw())
        .unwrap_or_else(|| panic!("no property {key:?}"));
    match &prop.value {
        Value::Choice(ChoiceValue::Fraction(Choice(
            _,
            ChoiceEnum::Range { default, min, max },
        ))) => (*default, *min, *max),
        other => panic!("not a fraction range: {other:?}"),
    }
}

fn fraction(num: u32, denom: u32) -> Fraction {
    Fraction { num, denom }
}

#[test]
fn framerate_is_variable_and_uncapped() {
    assert_eq!(
        fraction_range(FormatProperties::VideoFramerate),
        (fraction(0, 1), fraction(0, 1), fraction(1000, 1))
    );
}

#[test]
fn max_framerate_prefers_the_highest_rate() {
    assert_eq!(
        fraction_range(FormatProperties::VideoMaxFramerate),
        (fraction(1000, 1), fraction(0, 1), fraction(1000, 1))
    );
}

#[test]
fn negotiated_rate_prefers_max_framerate() {
    // KWin: variable rate (0/1), paced by maxFramerate.
    assert_eq!(
        negotiated_rate_hz(fraction(0, 1), fraction(120, 1)),
        Some(120.0)
    );
    assert_eq!(
        negotiated_rate_hz(fraction(60, 1), fraction(0, 1)),
        Some(60.0)
    );
    let ntsc = negotiated_rate_hz(fraction(0, 1), fraction(60_000, 1001)).unwrap();
    assert!((ntsc - 59.94).abs() < 0.01, "{ntsc}");
    // Unset, variable or malformed: unknown.
    assert_eq!(negotiated_rate_hz(fraction(0, 1), fraction(0, 1)), None);
    assert_eq!(negotiated_rate_hz(fraction(0, 0), fraction(5, 0)), None);
}

#[test]
fn enum_format_pod_is_a_valid_pod() {
    let bytes = enum_format_pod().unwrap();
    assert!(Pod::from_bytes(&bytes).is_some());
}
