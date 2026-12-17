//! Fixed vectors. Every expected byte string is laid out by hand from the D-Bus specification's message format
//! (offsets in the comments), never captured from the encoder.
#![allow(clippy::unwrap_used)]

use witty_dbus::{DbusError, Message, MessageType, Signature, Value, decode_body, encode_body};

fn sig(s: &str) -> Signature {
    Signature::parse(s).unwrap()
}

fn variant(v: Value) -> Value {
    Value::Variant(Box::new(v))
}

fn encode(values: &[Value], s: &str) -> Result<Vec<u8>, DbusError> {
    let mut out = Vec::new();
    encode_body(values, &sig(s), &mut out).map(|()| out)
}

mod bodies;
mod messages;
