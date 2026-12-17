//! The fixed 16 bytes of a message's header, checked, and the header fields' codes and types.

use super::{MAX_MESSAGE, MessageType};
use crate::value::Type;
use crate::wire::Decoder;
use crate::{DbusError, Signature, Value};

/// The fixed part of the header: everything before the header fields' contents.
pub(super) const FIXED_HEADER: usize = 16;
/// Header flag: the sender expects no reply. The only flag this crate keeps: `decode` reads the others
/// (`NO_AUTO_START`, `ALLOW_INTERACTIVE_AUTHORIZATION`) and drops them, and `encode` never sends them. Never
/// sending `NO_AUTO_START` lets the bus start an activatable service (a notification server) for a call.
pub(super) const NO_REPLY_EXPECTED: u8 = 0x1;

pub(super) const FIELD_PATH: u8 = 1;
pub(super) const FIELD_INTERFACE: u8 = 2;
pub(super) const FIELD_MEMBER: u8 = 3;
pub(super) const FIELD_ERROR_NAME: u8 = 4;
pub(super) const FIELD_REPLY_SERIAL: u8 = 5;
pub(super) const FIELD_DESTINATION: u8 = 6;
pub(super) const FIELD_SENDER: u8 = 7;
pub(super) const FIELD_SIGNATURE: u8 = 8;
pub(super) const FIELD_UNIX_FDS: u8 = 9;

/// The fixed 16 bytes, checked: byte order, version, and a total length within [`MAX_MESSAGE`].
pub(super) struct FixedHeader {
    pub(super) big_endian: bool,
    pub(super) kind: u8,
    pub(super) flags: u8,
    pub(super) serial: u32,
    /// Where the header fields end (before the padding to the body).
    pub(super) fields_end: usize,
    /// The whole message's length.
    pub(super) total: usize,
}

impl FixedHeader {
    pub(super) fn read(bytes: &[u8]) -> Result<Self, DbusError> {
        let raw = RawHeader::read(bytes)?;
        let cap = MAX_MESSAGE as u64;
        if raw.total > cap {
            return Err(DbusError::TooLarge {
                what: "message length",
                len: raw.total,
                cap,
            });
        }
        // Both fit in usize: they are at most MAX_MESSAGE.
        let to_usize = |v: u64| {
            usize::try_from(v).map_err(|_| DbusError::TooLarge {
                what: "message length",
                len: v,
                cap,
            })
        };
        Ok(Self {
            big_endian: raw.big_endian,
            kind: raw.kind,
            flags: raw.flags,
            serial: raw.serial,
            fields_end: to_usize(raw.fields_end)?,
            total: to_usize(raw.total)?,
        })
    }
}

/// The fixed 16 bytes with the lengths as given, before any cap.
struct RawHeader {
    big_endian: bool,
    kind: u8,
    flags: u8,
    serial: u32,
    fields_end: u64,
    total: u64,
}

impl RawHeader {
    pub(super) fn read(bytes: &[u8]) -> Result<Self, DbusError> {
        let Some(&[order, kind, flags, version, ..]) = bytes.get(..FIXED_HEADER) else {
            return Err(DbusError::Truncated("fewer than 16 bytes of header"));
        };
        let big_endian = match order {
            b'l' => false,
            b'B' => true,
            _ => return Err(DbusError::Malformed("an unknown byte order")),
        };
        if version != 1 {
            return Err(DbusError::Malformed("an unknown protocol version"));
        }
        let mut decoder = Decoder::new(bytes, 4, big_endian);
        let body_len = u64::from(decoder.u32()?);
        let serial = decoder.u32()?;
        let fields_len = u64::from(decoder.u32()?);
        // u64 cannot overflow: at most 16 + 2^32 + 7 + 2^32.
        let fields_end = 16 + fields_len;
        let total = fields_end.next_multiple_of(8) + body_len;
        Ok(Self {
            big_endian,
            kind,
            flags,
            serial,
            fields_end,
            total,
        })
    }
}

/// A frame's lengths, as its first 16 bytes give them.
pub(crate) struct FrameLength {
    /// The whole frame's length.
    pub(crate) total: u64,
    /// Where its header fields end (before the padding to the body).
    pub(crate) fields_end: u64,
}

/// A frame's lengths from its first 16 bytes, without the [`MAX_MESSAGE`] cap, so a reader can skip a frame
/// too large to decode without storing it.
///
/// # Errors
/// [`DbusError::Truncated`] below 16 bytes; [`DbusError::Malformed`] for an unknown byte order or protocol version
/// (nothing after such a prefix can be trusted to start a frame).
pub(crate) fn frame_length(prefix: &[u8]) -> Result<FrameLength, DbusError> {
    RawHeader::read(prefix).map(|h| FrameLength {
        total: h.total,
        fields_end: h.fields_end,
    })
}

/// The reply serial of a `MethodReturn` or `Error`, from `header`: the message's bytes through the end of its
/// header fields (bytes after that are ignored). `None` for any other type, or when the fields do not decode.
pub(crate) fn reply_serial_in(header: &[u8]) -> Option<u32> {
    let raw = RawHeader::read(header).ok()?;
    let reply = MessageType::from_code(raw.kind)
        .is_some_and(|kind| matches!(kind, MessageType::MethodReturn | MessageType::Error));
    if !reply {
        return None;
    }
    let fields = header.get(..usize::try_from(raw.fields_end).ok()?)?;
    let mut decoder = Decoder::new(fields, 12, raw.big_endian);
    let Value::Array(_, fields) = decoder.value(&header_fields_type()).ok()? else {
        return None;
    };
    decoder.finish().ok()?;
    fields.iter().find_map(|field| match field {
        Value::Struct(parts) => match parts.as_slice() {
            [Value::Byte(FIELD_REPLY_SERIAL), Value::Variant(value)] => match **value {
                Value::U32(serial) => Some(serial),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    })
}

/// `a(yv)`
pub(super) fn header_fields_type() -> Type {
    Type::Array(Box::new(Type::Struct(vec![Type::Byte, Type::Variant])))
}

/// `(yv)`
pub(super) fn header_field_signature() -> Signature {
    Signature::of(&Type::Struct(vec![Type::Byte, Type::Variant]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Message;

    /// `msg` encoded, and where its header fields end.
    fn encoded(mut msg: Message) -> (Vec<u8>, usize) {
        msg.serial = 1;
        let bytes = msg.encode().unwrap();
        let fields_end = FixedHeader::read(&bytes).unwrap().fields_end;
        (bytes, fields_end)
    }

    #[test]
    fn reply_serial_in_reads_only_replies() {
        let (reply, reply_end) = encoded(Message::method_return(7));
        assert_eq!(reply_serial_in(&reply[..reply_end]), Some(7));
        let (signal, signal_end) = encoded(Message::signal("/a", "org.example.I", "M"));
        assert_eq!(reply_serial_in(&signal[..signal_end]), None);
        assert_eq!(
            reply_serial_in(&reply[..reply_end - 1]),
            None,
            "truncated fields"
        );
    }
}
