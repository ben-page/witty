//! Whole messages: their bytes laid out by hand, their header fields and their length.

use super::*;

#[test]
fn hello_method_call_byte_for_byte() {
    let mut m = Message::method_call("/org/freedesktop/DBus", "Hello");
    m.serial = 1;
    m.interface = Some("org.freedesktop.DBus".into());
    m.destination = Some("org.freedesktop.DBus".into());

    let parts: &[&[u8]] = &[
        // 0: little-endian 'l', type 1 (method call), flags 0, protocol version 1
        b"l\x01\x00\x01",
        // 4: body length 0; 8: serial 1
        &[0, 0, 0, 0],
        &[1, 0, 0, 0],
        // 12: header field array length 109, counted from 16 to 125
        &[109, 0, 0, 0],
        // 16: struct (PATH=1, variant signature "o"); 20: length 21; 24..45 the path; 45: NUL
        b"\x01\x01o\x00",
        &[21, 0, 0, 0],
        b"/org/freedesktop/DBus\x00",
        // 46: pad to 48; (INTERFACE=2, "s"); 52: length 20; 56..76; 76: NUL
        &[0, 0],
        b"\x02\x01s\x00",
        &[20, 0, 0, 0],
        b"org.freedesktop.DBus\x00",
        // 77: pad to 80; (MEMBER=3, "s"); 84: length 5; 88..93 "Hello"; 93: NUL
        &[0, 0, 0],
        b"\x03\x01s\x00",
        &[5, 0, 0, 0],
        b"Hello\x00",
        // 94: pad to 96; (DESTINATION=6, "s"); 100: length 20; 104..124; 124: NUL
        &[0, 0],
        b"\x06\x01s\x00",
        &[20, 0, 0, 0],
        b"org.freedesktop.DBus\x00",
        // 125: pad the header to 128; the body is empty
        &[0, 0, 0],
    ];
    let want = parts.concat();
    assert_eq!(want.len(), 128);
    assert_eq!(m.encode().unwrap(), want);
    assert_eq!(Message::decode(&want).unwrap(), (m, 128));
}

#[test]
fn get_capabilities_reply_decodes() {
    let parts: &[&[u8]] = &[
        // 0: 'l', type 2 (method return), flags 1 (NO_REPLY_EXPECTED), version 1
        b"l\x02\x01\x01",
        // 4: body length 28; 8: serial 3; 12: header field array length 45 (16..61)
        &[28, 0, 0, 0],
        &[3, 0, 0, 0],
        &[45, 0, 0, 0],
        // 16: (REPLY_SERIAL=5, "u"); 20: 7
        b"\x05\x01u\x00",
        &[7, 0, 0, 0],
        // 24: (DESTINATION=6, "s"); 28: length 4; 32..36 ":1.5"; 36: NUL
        b"\x06\x01s\x00",
        &[4, 0, 0, 0],
        b":1.5\x00",
        // 37: pad to 40; (SIGNATURE=8, "g"); 44: signature length 2, "as", NUL
        &[0, 0, 0],
        b"\x08\x01g\x00",
        b"\x02as\x00",
        // 48: (SENDER=7, "s"), after SIGNATURE: fields come in any order; 52: length 4; 56..60 ":1.2"; 60: NUL
        b"\x07\x01s\x00",
        &[4, 0, 0, 0],
        b":1.2\x00",
        // 61: pad the header to 64
        &[0, 0, 0],
        // body 0: array byte length 24 (4..28); elements are 4-aligned, so no padding before the first
        &[24, 0, 0, 0],
        // 4: length 4, "body", NUL; 13: pad to 16; 16: length 7, "actions", NUL; ends at 28
        &[4, 0, 0, 0],
        b"body\x00",
        &[0, 0, 0],
        &[7, 0, 0, 0],
        b"actions\x00",
    ];
    let mut bytes = parts.concat();
    assert_eq!(bytes.len(), 92);

    let mut want = Message::method_return(7);
    want.serial = 3;
    want.no_reply = true;
    want.destination = Some(":1.5".into());
    want.sender = Some(":1.2".into());
    want.signature = sig("as");
    want.body = vec![Value::Array(
        sig("s"),
        vec![Value::Str("body".into()), Value::Str("actions".into())],
    )];
    assert_eq!(Message::decode(&bytes).unwrap(), (want.clone(), 92));

    // The start of the next message does not change the answer.
    bytes.extend(b"l\x01\x00\x01");
    assert_eq!(Message::decode(&bytes).unwrap(), (want, 92));
}

/// `NotificationClosed(id 42, reason 2)` from `/org/freedesktop/Notifications`, serial 9, in either byte order.
fn notification_closed_bytes(big_endian: bool) -> Vec<u8> {
    let u = |v: u32| {
        if big_endian {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let mut b = Vec::new();
    // 0: byte order, type 4 (signal), flags 0, version 1
    b.push(if big_endian { b'B' } else { b'l' });
    b.extend([4, 0, 1]);
    // 4: body length 8; 8: serial 9; 12: header field array length 120 (16..136)
    b.extend(u(8));
    b.extend(u(9));
    b.extend(u(120));
    // 16: (PATH=1, "o"); 20: length 30; 24..54 the path; 54: NUL
    b.extend(b"\x01\x01o\x00");
    b.extend(u(30));
    b.extend(b"/org/freedesktop/Notifications\x00");
    // 55: pad to 56; (INTERFACE=2, "s"); 60: length 29; 64..93; 93: NUL
    b.push(0);
    b.extend(b"\x02\x01s\x00");
    b.extend(u(29));
    b.extend(b"org.freedesktop.Notifications\x00");
    // 94: pad to 96; (MEMBER=3, "s"); 100: length 18; 104..122; 122: NUL
    b.extend([0, 0]);
    b.extend(b"\x03\x01s\x00");
    b.extend(u(18));
    b.extend(b"NotificationClosed\x00");
    // 123: pad to 128; (SIGNATURE=8, "g"); 132: length 2, "uu", NUL; the header ends at 136, already 8-aligned
    b.extend([0; 5]);
    b.extend(b"\x08\x01g\x00");
    b.extend(b"\x02uu\x00");
    // body 136: id 42, reason 2
    b.extend(u(42));
    b.extend(u(2));
    assert_eq!(b.len(), 144);
    b
}

fn notification_closed() -> Message {
    let mut m = Message::signal(
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
        "NotificationClosed",
    );
    m.serial = 9;
    m.signature = sig("uu");
    m.body = vec![Value::U32(42), Value::U32(2)];
    m
}

#[test]
fn notification_closed_signal_byte_for_byte() {
    let want = notification_closed_bytes(false);
    assert_eq!(notification_closed().encode().unwrap(), want);
    assert_eq!(
        Message::decode(&want).unwrap(),
        (notification_closed(), 144)
    );
}

#[test]
fn big_endian_message_decodes() {
    let bytes = notification_closed_bytes(true);
    assert_eq!(Message::needed(&bytes).unwrap(), Some(144));
    assert_eq!(
        Message::decode(&bytes).unwrap(),
        (notification_closed(), 144)
    );
}

#[test]
fn needed_reports_the_total_length() {
    let bytes = notification_closed_bytes(false);
    assert_eq!(Message::needed(&bytes[..15]).unwrap(), None);
    assert_eq!(Message::needed(&bytes[..16]).unwrap(), Some(144));
    assert!(matches!(
        Message::decode(&bytes[..100]),
        Err(DbusError::Truncated(_))
    ));
    assert!(matches!(
        Message::decode(&bytes[..15]),
        Err(DbusError::Truncated(_))
    ));
}

#[test]
fn required_header_fields_are_enforced() {
    let header_err = |m: &Message| matches!(m.encode(), Err(DbusError::BadHeader { .. }));

    let mut m = Message::method_call("/a", "M");
    assert!(header_err(&m), "serial 0");
    m.serial = 1;
    assert!(m.encode().is_ok());
    m.member = None;
    assert!(header_err(&m), "a method call needs MEMBER");
    let mut m = Message::method_call("/a", "M");
    m.serial = 1;
    m.path = None;
    assert!(header_err(&m), "a method call needs PATH");

    let mut m = notification_closed();
    m.interface = None;
    assert!(header_err(&m), "a signal needs INTERFACE");

    let mut m = Message::error(5, "org.example.Error.Failed");
    m.serial = 2;
    assert!(m.encode().is_ok());
    m.reply_serial = None;
    assert!(header_err(&m), "an error needs REPLY_SERIAL");
    let mut m = Message::error(5, "org.example.Error.Failed");
    m.serial = 2;
    m.error_name = None;
    assert!(header_err(&m), "an error needs ERROR_NAME");

    let mut m = Message::method_return(5);
    m.serial = 2;
    assert!(m.encode().is_ok());
    m.reply_serial = None;
    assert!(header_err(&m), "a return needs REPLY_SERIAL");

    // Names and paths are checked.
    for (field, bad) in [
        ("path", "/a//b"),
        ("path", "a/b"),
        ("path", "/a/"),
        ("member", "1abc"),
        ("member", "a.b"),
    ] {
        let mut m = Message::method_call("/a", "M");
        m.serial = 1;
        match field {
            "path" => m.path = Some(bad.into()),
            _ => m.member = Some(bad.into()),
        }
        assert!(header_err(&m), "{field} {bad}");
    }
    for bad in ["noDots", "a..b", "org.1x", ""] {
        let mut m = notification_closed();
        m.interface = Some(bad.into());
        assert!(header_err(&m), "interface {bad}");
    }
    for bad in [":", "a", ".a.b", ":1..2"] {
        let mut m = notification_closed();
        m.destination = Some(bad.into());
        assert!(header_err(&m), "destination {bad}");
    }
    let mut m = notification_closed();
    m.destination = Some(":1.42".into());
    m.sender = Some("org.kde.StatusNotifierWatcher".into());
    assert!(m.encode().is_ok());

    // Decoding checks the same rules: renumber the INTERFACE field (offset 56) to an unknown code, which a reader
    // ignores, and the signal lacks INTERFACE.
    let mut bytes = notification_closed_bytes(false);
    assert_eq!(bytes[56], 2);
    bytes[56] = 0x0a;
    assert!(matches!(
        Message::decode(&bytes),
        Err(DbusError::BadHeader {
            kind: MessageType::Signal,
            ..
        })
    ));
    // A zero serial is refused on decode too (offset 8).
    let mut bytes = notification_closed_bytes(false);
    bytes[8] = 0;
    assert!(Message::decode(&bytes).is_err());
}

#[test]
fn unknown_message_type_is_its_own_error() {
    // The Hello call with its type byte changed: the spec says a message of unknown type is ignored, so the
    // error must be distinct and `needed` must still give the length to skip.
    let mut m = Message::method_call("/org/freedesktop/DBus", "Hello");
    m.serial = 1;
    let mut bytes = m.encode().unwrap();
    let len = bytes.len();
    bytes[1] = 9;
    assert_eq!(Message::needed(&bytes).unwrap(), Some(len));
    assert!(matches!(
        Message::decode(&bytes),
        Err(DbusError::UnknownMessageType(9))
    ));
    // Type 0 is invalid, not unknown.
    bytes[1] = 0;
    assert!(matches!(
        Message::decode(&bytes),
        Err(DbusError::Malformed(_))
    ));
}
