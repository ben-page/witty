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

/// A fixed `Format` param for raw video, as the compositor answers an
/// `EnumFormat`; `size` is left out when `None`.
fn format_pod(format: VideoFormat, size: Option<(u32, u32)>) -> Vec<u8> {
    let mut properties = vec![
        spa::pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
        spa::pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        spa::pod::property!(FormatProperties::VideoFormat, Id, format),
    ];
    if let Some((width, height)) = size {
        properties.push(spa::pod::property!(
            FormatProperties::VideoSize,
            Rectangle,
            spa::utils::Rectangle { width, height }
        ));
    }
    let obj = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::Format.as_raw(),
        properties,
    };
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(obj))
        .map(|(cursor, _)| cursor.into_inner())
        .unwrap()
}

type Ready = crossbeam_channel::Receiver<Result<Negotiated, Arc<SourceError>>>;

/// A `State` wired to a queue and a `ready` receiver, and a format change on it.
fn negotiate(pod: &[u8]) -> (super::super::queue::FrameQueue, Ready) {
    let (frames, queue) = super::super::queue::channel();
    let (ready_tx, ready) = crossbeam_channel::bounded(1);
    let mut state = State {
        frames,
        ready: Some(ready_tx),
        size: None,
        failed: false,
        streamed: false,
    };
    let pod = Pod::from_bytes(pod).unwrap();
    on_param_changed(&mut state, ParamType::Format.as_raw(), Some(pod));
    (queue, ready)
}

#[test]
fn a_zero_size_format_fails_at_once() {
    let (mut queue, ready) = negotiate(&format_pod(VideoFormat::BGRx, Some((0, 0))));
    assert!(matches!(
        ready.try_recv().unwrap(),
        Err(e) if matches!(*e, SourceError::BadFormat("its size is zero"))
    ));
    assert!(matches!(
        queue.next_frame(Duration::ZERO),
        Err(crate::probe::ProbeError::Source(e))
            if matches!(*e, SourceError::BadFormat("its size is zero"))
    ));
}

#[test]
fn an_unparsable_format_fails_at_once() {
    // Not an object at all: `parse_format` rejects it.
    let pod = PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Int(7))
        .map(|(cursor, _)| cursor.into_inner())
        .unwrap();
    let (_queue, ready) = negotiate(&pod);
    assert!(matches!(
        ready.try_recv().unwrap(),
        Err(e) if matches!(*e, SourceError::BadFormat("it could not be parsed"))
    ));
}

#[test]
fn a_good_format_is_negotiated() {
    let (_queue, ready) = negotiate(&format_pod(VideoFormat::BGRx, Some((1920, 1080))));
    let negotiated = ready.try_recv().unwrap().unwrap();
    assert_eq!(negotiated.size, (1920, 1080));
}
