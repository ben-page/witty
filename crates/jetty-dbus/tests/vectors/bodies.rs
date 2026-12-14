//! Message bodies: the alignment and byte order of each value, their validation and the signatures.

use super::*;

#[test]
fn big_endian_fixed_types_decode() {
    let parts: &[&[u8]] = &[
        &[0x01],                                           // 0: y 1
        &[0x00],                                           // 1: pad to 2
        &[0xFF, 0xFE],                                     // 2: n -2
        &[0x01, 0x02],                                     // 4: q 0x0102
        &[0x00, 0x00],                                     // 6: pad to 8
        &[0, 0, 0, 1],                                     // 8: b true
        &[0xFF, 0xFF, 0xFF, 0xFD],                         // 12: i -3
        &[1, 2, 3, 4, 5, 6, 7, 8],                         // 16: x 0x0102030405060708
        &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE], // 24: t u64::MAX - 1
        &[0x3F, 0xF8, 0, 0, 0, 0, 0, 0],                   // 32: d 1.5
    ];
    let got = decode_body(&parts.concat(), true, &sig("ynqbixtd")).unwrap();
    assert_eq!(
        got,
        vec![
            Value::Byte(1),
            Value::I16(-2),
            Value::U16(0x0102),
            Value::Bool(true),
            Value::I32(-3),
            Value::I64(0x0102_0304_0506_0708),
            Value::U64(u64::MAX - 1),
            Value::F64(1.5),
        ]
    );
}

#[test]
fn struct_with_variant_holding_a_dict_is_aligned() {
    let values = vec![Value::Struct(vec![
        Value::Byte(5),
        variant(Value::Dict(
            sig("s"),
            sig("v"),
            vec![(Value::Str("k".into()), variant(Value::U32(7)))],
        )),
    ])];
    let parts: &[&[u8]] = &[
        // 0: the struct, 8-aligned: byte 5
        &[5],
        // 1: variant signature: length 5, "a{sv}", NUL (1..8)
        b"\x05a{sv}\x00",
        // 8: array byte length 16, counted from the first entry (16..32), not from after the length
        &[16, 0, 0, 0],
        // 12: pad to 16, a dict entry's 8-byte alignment
        &[0, 0, 0, 0],
        // 16: key: length 1, "k", NUL
        &[1, 0, 0, 0],
        b"k\x00",
        // 22: variant signature: length 1, "u", NUL
        b"\x01u\x00",
        // 25: pad to 28; 28: 7; ends at 32
        &[0, 0, 0],
        &[7, 0, 0, 0],
    ];
    let want = parts.concat();
    assert_eq!(encode(&values, "(yv)").unwrap(), want);
    assert_eq!(decode_body(&want, false, &sig("(yv)")).unwrap(), values);
}

#[test]
fn empty_array_still_pads_to_its_element_alignment() {
    let values = vec![Value::Dict(sig("s"), sig("v"), Vec::new())];
    // 0: array byte length 0; 4: pad to 8, where the first entry would start
    let want = [0u8, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(encode(&values, "a{sv}").unwrap(), want);
    assert_eq!(decode_body(&want, false, &sig("a{sv}")).unwrap(), values);
    assert!(matches!(
        decode_body(&want[..4], false, &sig("a{sv}")),
        Err(DbusError::Truncated(_))
    ));
}

#[test]
fn values_are_validated() {
    assert!(matches!(
        encode(&[Value::Str("a\0b".into())], "s"),
        Err(DbusError::InvalidValue(_))
    ));
    assert!(matches!(
        encode(&[Value::Path("a/b".into())], "o"),
        Err(DbusError::InvalidValue(_))
    ));
    assert!(matches!(
        encode(&[Value::Sig("a{vs}".into())], "g"),
        Err(DbusError::BadSignature { .. })
    ));
    assert!(
        encode(&[variant(Value::Struct(Vec::new()))], "v").is_err(),
        "an empty struct has no signature"
    );
    assert!(matches!(
        encode(&[Value::U32(1)], "s"),
        Err(DbusError::TypeMismatch(_))
    ));
    assert!(matches!(
        encode(&[Value::U32(1)], "uu"),
        Err(DbusError::TypeMismatch(_))
    ));
    assert!(matches!(
        encode(&[Value::Array(sig("u"), vec![Value::U32(1)])], "as"),
        Err(DbusError::TypeMismatch(_))
    ));
    assert!(matches!(
        encode(
            &[Value::Array(sig("u"), vec![Value::Str("x".into())])],
            "au"
        ),
        Err(DbusError::TypeMismatch(_))
    ));

    // Strings on the wire: no NUL inside, a NUL after, valid UTF-8; booleans are 0 or 1; padding is zero.
    let s = |body: &[u8]| decode_body(body, false, &sig("s"));
    assert!(matches!(
        s(b"\x03\x00\x00\x00a\x00b\x00"),
        Err(DbusError::Malformed(_))
    ));
    assert!(matches!(
        s(b"\x01\x00\x00\x00ax"),
        Err(DbusError::Malformed(_))
    ));
    assert!(matches!(
        s(b"\x01\x00\x00\x00\xff\x00"),
        Err(DbusError::Malformed(_))
    ));
    assert!(matches!(
        decode_body(b"\x02\x00\x00\x00", false, &sig("b")),
        Err(DbusError::Malformed(_))
    ));
    assert!(matches!(
        decode_body(b"\x01\x07\x00\x00\x05\x00\x00\x00", false, &sig("yu")),
        Err(DbusError::Malformed(_))
    ));
    assert!(matches!(
        decode_body(b"\x02\x00\x00\x00a/\x00", false, &sig("o")),
        Err(DbusError::Malformed(_))
    ));
    assert!(
        matches!(
            decode_body(b"\x01\x00\x00\x00\x01", false, &sig("u")),
            Err(DbusError::Malformed(_))
        ),
        "trailing"
    );
}

#[test]
fn signatures_follow_the_spec() {
    for good in [
        "",
        "y",
        "a{sv}",
        "(yv)",
        "aa{s(ii)}",
        "a{oa{sa{sv}}}",
        "ybnqiuxtdsogv",
    ] {
        assert_eq!(sig(good).as_str(), good);
    }
    assert!(matches!(
        Signature::parse("h"),
        Err(DbusError::UnsupportedType('h'))
    ));
    assert!(matches!(
        Signature::parse("a{sh}"),
        Err(DbusError::UnsupportedType('h'))
    ));
    for bad in [
        "a", "(", ")", "()", "{sv}", "a{vs}", "a{s}", "a{sss}", "a{(y)s}", "(y", "z", "a{sv",
    ] {
        assert!(
            matches!(Signature::parse(bad), Err(DbusError::BadSignature { .. })),
            "{bad}"
        );
    }
    assert!(Signature::parse(&"y".repeat(255)).is_ok());
    assert!(Signature::parse(&"y".repeat(256)).is_err());
    let arrays = |n: usize| format!("{}y", "a".repeat(n));
    assert!(Signature::parse(&arrays(32)).is_ok());
    assert!(Signature::parse(&arrays(33)).is_err());
    let structs = |n: usize| format!("{}y{}", "(".repeat(n), ")".repeat(n));
    assert!(Signature::parse(&structs(32)).is_ok());
    assert!(Signature::parse(&structs(33)).is_err());
}

/// An `ay` is one `Bytes` value and the wire bytes are those of a per-byte array: a length, then the bytes.
#[test]
fn ay_is_one_bytes_value() {
    // 0: length 3 (4 bytes); 4: the bytes.
    let plain: &[u8] = &[3, 0, 0, 0, 1, 2, 3];
    assert_eq!(encode(&[Value::Bytes(vec![1, 2, 3])], "ay").unwrap(), plain);
    assert_eq!(
        decode_body(plain, false, &sig("ay")).unwrap(),
        vec![Value::Bytes(vec![1, 2, 3])]
    );
    assert_eq!(
        Value::Bytes(vec![1]).signature().unwrap().as_str(),
        "ay",
        "its own signature"
    );

    // Big-endian: only the length changes.
    assert_eq!(
        decode_body(&[0, 0, 0, 2, 9, 8], true, &sig("ay")).unwrap(),
        vec![Value::Bytes(vec![9, 8])]
    );

    // An empty one: length 0, no bytes, and it stays `Bytes`.
    assert_eq!(encode(&[Value::Bytes(vec![])], "ay").unwrap(), [0, 0, 0, 0]);
    assert_eq!(
        decode_body(&[0, 0, 0, 0], false, &sig("ay")).unwrap(),
        vec![Value::Bytes(vec![])]
    );

    // The length prefix is 4-aligned after a byte: 0: y; 1..4: padding; 4: length; 8: the bytes.
    let after_byte: &[u8] = &[7, 0, 0, 0, 2, 0, 0, 0, 5, 6];
    assert_eq!(
        encode(&[Value::Byte(7), Value::Bytes(vec![5, 6])], "yay").unwrap(),
        after_byte
    );
    assert_eq!(
        decode_body(after_byte, false, &sig("yay")).unwrap(),
        vec![Value::Byte(7), Value::Bytes(vec![5, 6])]
    );

    // `aay`: the outer length counts from the first element; each inner `ay` starts 4-aligned.
    // length 2, two bytes (the elements of `aay` are arrays, 4-aligned).
    let nested: &[u8] = &[
        14, 0, 0, 0, // 0: outer byte length, counted from the first element (4..18)
        1, 0, 0, 0, 0xAA, // 4: first ay: length 1, byte
        0, 0, 0, // 9: pad to 12
        2, 0, 0, 0, 0xBB, 0xCC, // 12: second ay: length 2, bytes
    ];
    let want = vec![Value::Array(
        sig("ay"),
        vec![Value::Bytes(vec![0xAA]), Value::Bytes(vec![0xBB, 0xCC])],
    )];
    assert_eq!(encode(&want, "aay").unwrap(), nested);
    assert_eq!(decode_body(nested, false, &sig("aay")).unwrap(), want);
    let empty_outer = [0, 0, 0, 0];
    assert_eq!(
        decode_body(&empty_outer, false, &sig("aay")).unwrap(),
        vec![Value::Array(sig("ay"), vec![])]
    );

    // In a variant: 0: signature length 2, "ay", NUL (0..4); 4: length 1; 8: the byte.
    let in_variant: &[u8] = &[2, b'a', b'y', 0, 1, 0, 0, 0, 0x42];
    assert_eq!(
        encode(&[variant(Value::Bytes(vec![0x42]))], "v").unwrap(),
        in_variant
    );
    assert_eq!(
        decode_body(in_variant, false, &sig("v")).unwrap(),
        vec![variant(Value::Bytes(vec![0x42]))]
    );

    // In `(iiay)`: 0: i 7; 4: i 8; 8: length 2; 12: the bytes.
    let pixmap: &[u8] = &[7, 0, 0, 0, 8, 0, 0, 0, 2, 0, 0, 0, 9, 10];
    let want = vec![Value::Struct(vec![
        Value::I32(7),
        Value::I32(8),
        Value::Bytes(vec![9, 10]),
    ])];
    assert_eq!(encode(&want, "(iiay)").unwrap(), pixmap);
    assert_eq!(decode_body(pixmap, false, &sig("(iiay)")).unwrap(), want);

    // An `ay` has one representation: a per-byte array is a type mismatch, not a second spelling.
    assert!(matches!(
        encode(&[Value::Array(sig("y"), vec![Value::Byte(1)])], "ay"),
        Err(DbusError::TypeMismatch(_))
    ));
    // `Bytes` is only for `ay`.
    assert!(matches!(
        encode(&[Value::Bytes(vec![1])], "au"),
        Err(DbusError::TypeMismatch(_))
    ));

    // A length above MAX_ARRAY is refused as too large, one past the bytes present as truncated; neither
    // allocates from the length (the bytes are not there).
    let over = u32::try_from(jetty_dbus::MAX_ARRAY + 1)
        .unwrap()
        .to_le_bytes();
    assert!(matches!(
        decode_body(&over, false, &sig("ay")),
        Err(DbusError::TooLarge { .. })
    ));
    assert!(matches!(
        decode_body(&[0xFF, 0xFF, 0xFF, 0xF0, 1], false, &sig("ay")),
        Err(DbusError::TooLarge { .. })
    ));
    assert!(matches!(
        decode_body(&[4, 0, 0, 0, 1, 2, 3], false, &sig("ay")),
        Err(DbusError::Truncated(_))
    ));
    assert!(matches!(
        decode_body(&[3], false, &sig("ay")),
        Err(DbusError::Truncated(_))
    ));
    // The longest legal one round-trips.
    let longest = Value::Bytes(vec![0x5A; jetty_dbus::MAX_ARRAY]);
    let wire = encode(std::slice::from_ref(&longest), "ay").unwrap();
    assert_eq!(
        decode_body(&wire, false, &sig("ay")).unwrap(),
        vec![longest]
    );
    assert!(encode(&[Value::Bytes(vec![0; jetty_dbus::MAX_ARRAY + 1])], "ay").is_err());
}
