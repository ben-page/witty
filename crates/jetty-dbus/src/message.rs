//! D-Bus messages: the fixed header, the header fields and the body.
//!
//! Layout: byte order (`l` or `B`), type, flags, version 1, body length (u32), serial (u32), then the header fields
//! `a(yv)` (whose length is the u32 at offset 12), padding to 8, and the body.

mod header;
mod names;

use self::header::{
    FIELD_DESTINATION, FIELD_ERROR_NAME, FIELD_INTERFACE, FIELD_MEMBER, FIELD_PATH,
    FIELD_REPLY_SERIAL, FIELD_SENDER, FIELD_SIGNATURE, FIELD_UNIX_FDS, FIXED_HEADER, FixedHeader,
    NO_REPLY_EXPECTED, header_field_signature, header_fields_type,
};
#[cfg(unix)]
pub(crate) use self::header::{FrameLength, frame_length, reply_serial_in};
use self::names::{is_bus_name, is_interface_name, is_member_name};
use crate::value::is_object_path;
use crate::wire::{Decoder, Encoder, decode_values, encode_body, too_large};
use crate::{DbusError, Signature, Value};

/// The largest message this client sends or accepts (1 MiB): far above what the tray exchanges. A larger one is an
/// error, never an allocation.
pub const MAX_MESSAGE: usize = 1 << 20;
/// The most elements one array may hold.
pub const MAX_ARRAY: usize = 1 << 16;
/// The most values decoding one message may build, containers and header fields included (`MAX_MESSAGE / 8`).
///
/// Every value takes at least one byte on the wire but 72 bytes as a [`Value`], so without this a
/// legal 1 MiB message of tiny values could expand to about 90 MB. At one value per 8 wire bytes the worst case is
/// about 9 MB of values (plus the vectors' growth slack). A byte array (`ay`) is one value, so a full set of tray
/// icon pixmaps (`a(iiay)`, 16 to 128 px ARGB32) is a few dozen values however many bytes it holds.
pub const MAX_VALUES: usize = MAX_MESSAGE / 8;

/// A message's type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MessageType {
    /// A call; needs `path` and `member`.
    MethodCall,
    /// A successful reply; needs `reply_serial`.
    MethodReturn,
    /// An error reply; needs `error_name` and `reply_serial`.
    Error,
    /// A broadcast; needs `path`, `interface` and `member`.
    Signal,
}

impl MessageType {
    fn code(self) -> u8 {
        match self {
            MessageType::MethodCall => 1,
            MessageType::MethodReturn => 2,
            MessageType::Error => 3,
            MessageType::Signal => 4,
        }
    }

    fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            1 => MessageType::MethodCall,
            2 => MessageType::MethodReturn,
            3 => MessageType::Error,
            4 => MessageType::Signal,
            _ => return None,
        })
    }
}

/// A D-Bus message. Encoding always writes little-endian; decoding reads either byte order.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Message {
    /// The message's type.
    pub kind: MessageType,
    /// The sender's serial for this message, never 0 on the wire.
    pub serial: u32,
    /// The serial of the call this replies to (`REPLY_SERIAL`).
    pub reply_serial: Option<u32>,
    /// The object path (`PATH`).
    pub path: Option<String>,
    /// The interface (`INTERFACE`).
    pub interface: Option<String>,
    /// The method or signal name (`MEMBER`).
    pub member: Option<String>,
    /// The error's name (`ERROR_NAME`).
    pub error_name: Option<String>,
    /// The bus name it is sent to (`DESTINATION`).
    pub destination: Option<String>,
    /// The sender's unique name (`SENDER`), filled in by the bus.
    pub sender: Option<String>,
    /// The body's signature (`SIGNATURE`), empty for no body.
    pub signature: Signature,
    /// The body's values.
    pub body: Vec<Value>,
    /// The `NO_REPLY_EXPECTED` flag. The other flags are read and dropped, and never sent (see
    /// `NO_REPLY_EXPECTED` in `message/header.rs`).
    pub no_reply: bool,
}

impl Message {
    fn new(kind: MessageType) -> Self {
        Self {
            kind,
            serial: 0,
            reply_serial: None,
            path: None,
            interface: None,
            member: None,
            error_name: None,
            destination: None,
            sender: None,
            signature: Signature::default(),
            body: Vec::new(),
            no_reply: false,
        }
    }

    /// A method call of `member` on `path`, with serial 0 (the connection assigns one) and no body.
    pub fn method_call(path: &str, member: &str) -> Self {
        Self {
            path: Some(path.to_owned()),
            member: Some(member.to_owned()),
            ..Self::new(MessageType::MethodCall)
        }
    }

    /// A signal `interface.member` from `path`, with serial 0 and no body.
    pub fn signal(path: &str, interface: &str, member: &str) -> Self {
        Self {
            path: Some(path.to_owned()),
            interface: Some(interface.to_owned()),
            member: Some(member.to_owned()),
            ..Self::new(MessageType::Signal)
        }
    }

    /// A successful reply to the call with serial `reply_serial`, with serial 0 and no body.
    pub fn method_return(reply_serial: u32) -> Self {
        Self {
            reply_serial: Some(reply_serial),
            ..Self::new(MessageType::MethodReturn)
        }
    }

    /// An error reply named `error_name` to the call with serial `reply_serial`, with serial 0 and no body.
    pub fn error(reply_serial: u32, error_name: &str) -> Self {
        Self {
            reply_serial: Some(reply_serial),
            error_name: Some(error_name.to_owned()),
            ..Self::new(MessageType::Error)
        }
    }

    /// Encodes the message, little-endian.
    ///
    /// # Errors
    /// [`DbusError::BadHeader`] for a zero serial, a missing required field or an invalid name or path; what
    /// [`encode_body`] returns for the body; [`DbusError::TooLarge`] for a message over [`MAX_MESSAGE`].
    pub fn encode(&self) -> Result<Vec<u8>, DbusError> {
        self.validate()?;
        let flags = if self.no_reply { NO_REPLY_EXPECTED } else { 0 };
        let mut out = Vec::with_capacity(128);
        out.extend_from_slice(&[b'l', self.kind.code(), flags, 1]);
        out.extend_from_slice(&[0; 4]); // body length, filled in below
        out.extend_from_slice(&self.serial.to_le_bytes());
        let mut encoder = Encoder::new(&mut out, 0);
        encoder.value(
            &header_fields_type(),
            &Value::Array(header_field_signature(), self.header_fields()),
        )?;
        encoder.align(8);
        let body_start = out.len();
        encode_body(&self.body, &self.signature, &mut out)?;
        if out.len() > MAX_MESSAGE {
            return Err(too_large("message length", out.len(), MAX_MESSAGE));
        }
        let body_len = u32::try_from(out.len() - body_start)
            .map_err(|_| too_large("body length", out.len() - body_start, MAX_MESSAGE))?;
        if let Some(slot) = out.get_mut(4..8) {
            slot.copy_from_slice(&body_len.to_le_bytes());
        }
        Ok(out)
    }

    /// Decodes one message from the start of `bytes`, in either byte order. Returns the message and the number of
    /// bytes it used; anything after that is the next message.
    ///
    /// # Errors
    /// [`DbusError::Truncated`] when `bytes` holds less than the whole message; what [`Message::needed`] returns
    /// for the fixed header; [`DbusError::UnknownMessageType`] for a type above 4 (skip the frame: its length is
    /// valid); [`DbusError::Malformed`] for type 0 or invalid header fields; [`DbusError::BadHeader`] for a missing
    /// required field or an invalid name or path; what [`decode_body`](crate::decode_body) returns for the body;
    /// [`DbusError::TooManyValues`] when the header and body together hold more than [`MAX_VALUES`] values.
    pub fn decode(bytes: &[u8]) -> Result<(Message, usize), DbusError> {
        if bytes.len() < FIXED_HEADER {
            return Err(DbusError::Truncated("fewer than 16 bytes of header"));
        }
        let fixed = FixedHeader::read(bytes)?;
        let total = fixed.total;
        let bytes = bytes
            .get(..total)
            .ok_or(DbusError::Truncated("an incomplete message"))?;
        let kind = match MessageType::from_code(fixed.kind) {
            Some(kind) => kind,
            None if fixed.kind == 0 => return Err(DbusError::Malformed("message type 0")),
            None => return Err(DbusError::UnknownMessageType(fixed.kind)),
        };
        if fixed.serial == 0 {
            return Err(DbusError::Malformed("serial 0"));
        }

        // The header fields array, read from a view that ends where it does.
        let header = bytes
            .get(..fixed.fields_end)
            .ok_or(DbusError::Truncated("an incomplete header"))?;
        let mut decoder = Decoder::new(header, 12, fixed.big_endian);
        let fields = decoder.value(&header_fields_type())?;
        decoder.finish()?;
        let budget = decoder.values_left();

        let mut decoder = Decoder::new(bytes, fixed.fields_end, fixed.big_endian);
        decoder.align(8)?;
        let body = bytes
            .get(decoder.pos()..)
            .ok_or(DbusError::Truncated("an incomplete body"))?;

        let mut message = Message::new(kind);
        message.serial = fixed.serial;
        message.no_reply = fixed.flags & NO_REPLY_EXPECTED != 0;
        message.read_fields(fields)?;
        message.validate()?;
        message.body = decode_values(body, fixed.big_endian, &message.signature, budget)?;
        Ok((message, total))
    }

    /// The whole message's length, from its first 16 bytes: `Ok(None)` until 16 bytes are available.
    ///
    /// # Errors
    /// [`DbusError::Malformed`] for an unknown byte order or protocol version; [`DbusError::TooLarge`] for a
    /// message over [`MAX_MESSAGE`].
    pub fn needed(prefix: &[u8]) -> Result<Option<usize>, DbusError> {
        if prefix.len() < FIXED_HEADER {
            return Ok(None);
        }
        FixedHeader::read(prefix).map(|h| Some(h.total))
    }

    /// The header fields to encode, in field-code order.
    fn header_fields(&self) -> Vec<Value> {
        let field = |code: u8, value: Value| {
            Value::Struct(vec![Value::Byte(code), Value::Variant(Box::new(value))])
        };
        let mut fields = Vec::new();
        if let Some(p) = &self.path {
            fields.push(field(FIELD_PATH, Value::Path(p.clone())));
        }
        let strings = [
            (FIELD_INTERFACE, &self.interface),
            (FIELD_MEMBER, &self.member),
            (FIELD_ERROR_NAME, &self.error_name),
        ];
        for (code, s) in strings {
            if let Some(s) = s {
                fields.push(field(code, Value::Str(s.clone())));
            }
        }
        if let Some(r) = self.reply_serial {
            fields.push(field(FIELD_REPLY_SERIAL, Value::U32(r)));
        }
        for (code, s) in [
            (FIELD_DESTINATION, &self.destination),
            (FIELD_SENDER, &self.sender),
        ] {
            if let Some(s) = s {
                fields.push(field(code, Value::Str(s.clone())));
            }
        }
        if !self.signature.is_empty() {
            fields.push(field(
                FIELD_SIGNATURE,
                Value::Sig(self.signature.as_str().to_owned()),
            ));
        }
        fields
    }

    /// Fills the header fields from a decoded `a(yv)`. Unknown field codes are ignored, as the spec requires.
    fn read_fields(&mut self, fields: Value) -> Result<(), DbusError> {
        let Value::Array(_, fields) = fields else {
            return Err(DbusError::Malformed("header fields are not an array"));
        };
        let mut seen = 0u16;
        for field in fields {
            let Value::Struct(parts) = field else {
                return Err(DbusError::Malformed("a header field is not a struct"));
            };
            let mut parts = parts.into_iter();
            let (Some(Value::Byte(code)), Some(Value::Variant(value)), None) =
                (parts.next(), parts.next(), parts.next())
            else {
                return Err(DbusError::Malformed("a header field is not (yv)"));
            };
            if code == 0 {
                return Err(DbusError::Malformed("header field code 0"));
            }
            if code <= FIELD_UNIX_FDS {
                let bit = 1u16 << code;
                if seen & bit != 0 {
                    return Err(DbusError::Malformed("a repeated header field"));
                }
                seen |= bit;
            }
            let wrong = DbusError::Malformed("a header field with the wrong type");
            match (code, *value) {
                (FIELD_PATH, Value::Path(p)) => self.path = Some(p),
                (FIELD_INTERFACE, Value::Str(s)) => self.interface = Some(s),
                (FIELD_MEMBER, Value::Str(s)) => self.member = Some(s),
                (FIELD_ERROR_NAME, Value::Str(s)) => self.error_name = Some(s),
                (FIELD_REPLY_SERIAL, Value::U32(r)) => self.reply_serial = Some(r),
                (FIELD_DESTINATION, Value::Str(s)) => self.destination = Some(s),
                (FIELD_SENDER, Value::Str(s)) => self.sender = Some(s),
                (FIELD_SIGNATURE, Value::Sig(s)) => {
                    self.signature = Signature::parse(&s)
                        .map_err(|_| DbusError::Malformed("an invalid signature"))?;
                }
                (FIELD_UNIX_FDS, Value::U32(0)) => {}
                (FIELD_UNIX_FDS, Value::U32(_)) => return Err(DbusError::UnsupportedType('h')),
                (FIELD_PATH..=FIELD_UNIX_FDS, _) => return Err(wrong),
                _ => {} // a field this client does not know
            }
        }
        Ok(())
    }

    /// The header rules both encoding and decoding enforce.
    fn validate(&self) -> Result<(), DbusError> {
        let bad = |reason| DbusError::BadHeader {
            kind: self.kind,
            reason,
        };
        if self.serial == 0 {
            return Err(bad("serial 0"));
        }
        let (path, interface, member, error_name, reply_serial) = match self.kind {
            MessageType::MethodCall => (true, false, true, false, false),
            MessageType::MethodReturn => (false, false, false, false, true),
            MessageType::Error => (false, false, false, true, true),
            MessageType::Signal => (true, true, true, false, false),
        };
        if path && self.path.is_none() {
            return Err(bad("no PATH"));
        }
        if interface && self.interface.is_none() {
            return Err(bad("no INTERFACE"));
        }
        if member && self.member.is_none() {
            return Err(bad("no MEMBER"));
        }
        if error_name && self.error_name.is_none() {
            return Err(bad("no ERROR_NAME"));
        }
        if reply_serial && self.reply_serial.is_none() {
            return Err(bad("no REPLY_SERIAL"));
        }
        if self.reply_serial == Some(0) {
            return Err(bad("REPLY_SERIAL 0"));
        }
        if self.path.as_deref().is_some_and(|p| !is_object_path(p)) {
            return Err(bad("an invalid object path"));
        }
        if self
            .interface
            .as_deref()
            .is_some_and(|i| !is_interface_name(i))
        {
            return Err(bad("an invalid interface name"));
        }
        if self
            .error_name
            .as_deref()
            .is_some_and(|e| !is_interface_name(e))
        {
            return Err(bad("an invalid error name"));
        }
        if self.member.as_deref().is_some_and(|m| !is_member_name(m)) {
            return Err(bad("an invalid member name"));
        }
        if [&self.destination, &self.sender]
            .into_iter()
            .flatten()
            .any(|n| !is_bus_name(n))
        {
            return Err(bad("an invalid bus name"));
        }
        Ok(())
    }
}
