//! Hand-built hostile input: oversize lengths, deep nesting and the caps on decoded values.

use super::*;

/// A valid little-endian message whose body is `ay` holding `[1, 2, 3]`.
fn byte_array_message() -> Vec<u8> {
    let mut m = Message::signal("/a", "org.example.I", "M");
    m.serial = 1;
    m.signature = sig("ay");
    m.body = vec![Value::Bytes(vec![1, 2, 3])];
    m.encode().unwrap()
}

/// `n` nested variants around a byte.
fn nested_variants(n: usize) -> Vec<u8> {
    let mut b = b"\x01v\x00".repeat(n - 1);
    b.extend(b"\x01y\x00\x2a");
    b
}

fn too_large<T>(r: &Result<T, DbusError>) -> bool {
    matches!(r, Err(DbusError::TooLarge { .. }))
}

fn truncated<T>(r: &Result<T, DbusError>) -> bool {
    matches!(r, Err(DbusError::Truncated(_)))
}

/// 32 arrays around 32 structs around one `inner` type code.
fn deep_signature(inner: char) -> String {
    format!(
        "{}{}{inner}{}",
        "a".repeat(32),
        "(".repeat(32),
        ")".repeat(32)
    )
}

/// A body for [`deep_signature`]: array `k` (1-based) has its length at `4(k-1)` and its one element from `4k`; the
/// 32nd array's struct elements start at 128, already 8-aligned, where `prefix` and then the byte 42 sit.
fn deep_body(prefix: &[u8]) -> Vec<u8> {
    let end = u32::try_from(128 + prefix.len() + 1).unwrap();
    let mut b = Vec::new();
    for k in 1..=32u32 {
        b.extend((end - 4 * k).to_le_bytes());
    }
    b.extend(prefix);
    b.push(42);
    b
}

/// Each hostile length is refused by the check that compares it against the bytes present and the caps, before
/// anything is allocated from it: the error kind shows which check fired.
#[test]
fn hostile_lengths_are_refused() {
    // An array claiming 0xFFFF_FFF0 bytes.
    let body = [0xF0, 0xFF, 0xFF, 0xFF, 1, 2, 3, 4];
    assert!(too_large(&decode_body(&body, false, &sig("ay"))));
    assert!(
        too_large(&decode_body(&[0xFF, 0xFF, 0xFF, 0xF0, 1], true, &sig("ay"))),
        "big-endian"
    );
    // The same inside a message: the array length sits at the body's start.
    let mut bytes = byte_array_message();
    let body_at = bytes.len() - 7; // length (4) + three bytes
    bytes[body_at..body_at + 4].copy_from_slice(&0xFFFF_FFF0_u32.to_le_bytes());
    assert!(too_large(&Message::decode(&bytes)));
    // An array one byte past the body.
    bytes[body_at..body_at + 4].copy_from_slice(&4u32.to_le_bytes());
    assert!(truncated(&Message::decode(&bytes)));
    // More elements than MAX_ARRAY, though the bytes are all there.
    let mut body = u32::try_from(MAX_ARRAY + 1).unwrap().to_le_bytes().to_vec();
    body.resize(4 + MAX_ARRAY + 1, 0);
    assert!(too_large(&decode_body(&body, false, &sig("ay"))));

    // A string length past the end, and one at u32::MAX.
    assert!(truncated(&decode_body(
        b"\x10\x00\x00\x00ab\x00",
        false,
        &sig("s")
    )));
    assert!(truncated(&decode_body(
        b"\xff\xff\xff\xffab\x00",
        false,
        &sig("s")
    )));
    assert!(truncated(&decode_body(b"\x09ab\x00", false, &sig("g"))));

    // Nesting: the spec's 64 containers decode, the 65th is refused; a deep pile never overflows the stack.
    assert!(decode_body(&nested_variants(64), false, &sig("v")).is_ok());
    assert!(matches!(
        decode_body(&nested_variants(65), false, &sig("v")),
        Err(DbusError::TooDeep(64))
    ));
    assert!(matches!(
        decode_body(&nested_variants(100_000), false, &sig("v")),
        Err(DbusError::TooDeep(64))
    ));
    // Inside 32 arrays and 32 structs (64 containers), a byte decodes and a variant (the 65th) is refused.
    assert!(decode_body(&deep_body(b""), false, &sig(&deep_signature('y'))).is_ok());
    assert!(matches!(
        decode_body(&deep_body(b"\x01y\x00"), false, &sig(&deep_signature('v'))),
        Err(DbusError::TooDeep(64))
    ));

    // A header field array claiming 1 GiB, and a body claiming 1 GiB.
    let mut bytes = byte_array_message();
    bytes[12..16].copy_from_slice(&0x4000_0000_u32.to_le_bytes());
    assert!(too_large(&Message::needed(&bytes)));
    assert!(too_large(&Message::decode(&bytes)));
    let mut bytes = byte_array_message();
    bytes[4..8].copy_from_slice(&0x4000_0000_u32.to_le_bytes());
    assert!(too_large(&Message::decode(&bytes)));

    // A body larger than MAX_MESSAGE is refused before it is read.
    assert!(too_large(&decode_body(
        &vec![0; MAX_MESSAGE + 1],
        false,
        &sig("ay")
    )));
}

#[test]
fn needed_rejects_oversize() {
    let header = |body_len: u32, fields_len: u32| {
        let mut b = b"l\x01\x00\x01".to_vec();
        b.extend(body_len.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(fields_len.to_le_bytes());
        b
    };
    assert!(
        matches!(
            Message::needed(&header(2 << 20, 0)),
            Err(DbusError::TooLarge { .. })
        ),
        "2 MiB body"
    );
    assert!(
        matches!(
            Message::needed(&header(0, 2 << 20)),
            Err(DbusError::TooLarge { .. })
        ),
        "2 MiB fields"
    );
    assert!(matches!(
        Message::needed(&header(u32::MAX, u32::MAX)),
        Err(DbusError::TooLarge { .. })
    ));
    let edge = u32::try_from(MAX_MESSAGE - 16).unwrap();
    assert_eq!(
        Message::needed(&header(edge, 0)).unwrap(),
        Some(MAX_MESSAGE)
    );
    assert!(matches!(
        Message::needed(&header(edge + 1, 0)),
        Err(DbusError::TooLarge { .. })
    ));
    // Wrong byte order or protocol version.
    let mut b = header(0, 0);
    b[0] = b'x';
    assert!(matches!(Message::needed(&b), Err(DbusError::Malformed(_))));
    let mut b = header(0, 0);
    b[3] = 2;
    assert!(matches!(Message::needed(&b), Err(DbusError::Malformed(_))));
}

/// A body `aay` whose `n` inner arrays are empty: `1 + n` decoded values, an `ay` being one.
fn byte_arrays(n: usize) -> Vec<Value> {
    vec![Value::Array(sig("ay"), vec![Value::Bytes(Vec::new()); n])]
}

/// The decoder counts every value it builds (containers included) and refuses a message past `MAX_VALUES`, so a
/// legal-sized message cannot expand into tens of megabytes of `Value`s.
#[test]
fn decoded_values_are_capped() {
    assert_eq!(MAX_VALUES, MAX_MESSAGE / 8);
    // Two `aay` bodies: (1 + first) + (1 + second) values, exactly MAX_VALUES.
    let first = MAX_ARRAY;
    let second = MAX_VALUES - 2 - first;
    let sigs = sig("aayaay");
    let two = |second: usize| [byte_arrays(first), byte_arrays(second)].concat();
    let mut at_cap = Vec::new();
    encode_body(&two(second), &sigs, &mut at_cap).unwrap();
    assert_eq!(decode_body(&at_cap, false, &sigs).unwrap(), two(second));

    let mut over = Vec::new();
    encode_body(&two(second + 1), &sigs, &mut over).unwrap();
    assert!(matches!(
        decode_body(&over, false, &sigs),
        Err(DbusError::TooManyValues(MAX_VALUES))
    ));

    // In a message the header's values count against the same budget: a body at the cap is one too many.
    let mut m = Message::signal("/a", "org.example.I", "M");
    m.serial = 1;
    m.signature = sigs.clone();
    m.body = two(second);
    let bytes = m.encode().unwrap();
    assert!(matches!(
        Message::decode(&bytes),
        Err(DbusError::TooManyValues(MAX_VALUES))
    ));
}
