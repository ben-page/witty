//! The D-Bus marshalling format: values to bytes and back.
//!
//! Every value is aligned to its type's boundary, counted from the start of the message; a body starts on an 8-byte
//! boundary, so counting from the body's start is the same. Padding is zero bytes. An array's byte length counts
//! from its first element, after the padding that aligns it.
//!
//! The decoder never trusts a length: each one is checked against the bytes present (and [`MAX_MESSAGE`],
//! [`MAX_ARRAY`]) before it is used, nothing is pre-allocated from a length, nesting is capped at 64 containers, so
//! recursion is bounded too, and one message may build at most [`MAX_VALUES`] values.

mod decode;
mod encode;

pub(crate) use self::decode::Decoder;
pub(crate) use self::encode::Encoder;
use crate::message::{MAX_MESSAGE, MAX_VALUES};
use crate::{DbusError, Signature, Value};

/// Room left in [`MAX_MESSAGE`] for a reply's header (its fields take a few hundred bytes).
const REPLY_HEADER_ROOM: usize = 4096;

/// Whether a reply with body `values` of signature `sig` encodes and fits in one message, so state an object
/// accepts can always be served.
pub(crate) fn fits_in_a_reply(values: &[Value], sig: &Signature) -> bool {
    let mut out = Vec::new();
    encode_body(values, sig, &mut out).is_ok() && out.len() <= MAX_MESSAGE - REPLY_HEADER_ROOM
}

/// Appends `values`, marshalled little-endian against `sig`, to `out`. Alignment counts from `out`'s length on
/// entry, which must be an 8-byte boundary of the message (true for a body).
///
/// # Errors
/// [`DbusError::TypeMismatch`] when the values do not match `sig`; [`DbusError::InvalidValue`] or
/// [`DbusError::BadSignature`] for an invalid string, path, signature or struct; [`DbusError::TooLarge`] or
/// [`DbusError::TooDeep`] past the caps. On error `out` may hold a partial body.
pub fn encode_body(values: &[Value], sig: &Signature, out: &mut Vec<u8>) -> Result<(), DbusError> {
    let types = sig.types()?;
    if types.len() != values.len() {
        return Err(DbusError::TypeMismatch(sig.as_str().to_owned()));
    }
    let base = out.len();
    let mut encoder = Encoder::new(out, base);
    for (t, v) in types.iter().zip(values) {
        encoder.value(t, v)?;
    }
    Ok(())
}

/// Decodes a whole body: `bytes` holds exactly the values of `sig`, starting on an 8-byte boundary.
///
/// # Errors
/// [`DbusError::TooLarge`] for a body over [`MAX_MESSAGE`] or a length past a cap; [`DbusError::Truncated`] when a
/// value runs past the end; [`DbusError::TooDeep`] past 64 nested containers; [`DbusError::Malformed`] for invalid
/// bytes (non-zero padding, a boolean other than 0 or 1, a string that is not UTF-8 or holds NUL, a bad object path
/// or signature, bytes left over); [`DbusError::TooManyValues`] past [`MAX_VALUES`] values.
pub fn decode_body(
    bytes: &[u8],
    big_endian: bool,
    sig: &Signature,
) -> Result<Vec<Value>, DbusError> {
    decode_values(bytes, big_endian, sig, MAX_VALUES)
}

/// [`decode_body`] with at most `budget` values left of the message's [`MAX_VALUES`].
pub(crate) fn decode_values(
    bytes: &[u8],
    big_endian: bool,
    sig: &Signature,
    budget: usize,
) -> Result<Vec<Value>, DbusError> {
    if bytes.len() > MAX_MESSAGE {
        return Err(too_large("body length", bytes.len(), MAX_MESSAGE));
    }
    let types = sig.types()?;
    let mut decoder = Decoder::new(bytes, 0, big_endian);
    decoder.values_left = budget.min(MAX_VALUES);
    let values = types
        .iter()
        .map(|t| decoder.value(t))
        .collect::<Result<Vec<_>, _>>()?;
    decoder.finish()?;
    Ok(values)
}

/// A [`DbusError::TooLarge`] for `what` of `len` past `cap`.
pub(crate) fn too_large(what: &'static str, len: usize, cap: usize) -> DbusError {
    let wide = |v: usize| u64::try_from(v).unwrap_or(u64::MAX);
    DbusError::TooLarge {
        what,
        len: wide(len),
        cap: wide(cap),
    }
}
