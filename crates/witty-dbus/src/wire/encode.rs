//! The marshalling [`Encoder`]: values to bytes, little-endian by default.

use super::too_large;
use crate::message::{MAX_ARRAY, MAX_MESSAGE};
use crate::value::{MAX_DEPTH, Type, is_object_path, parse_types};
use crate::{DbusError, Value};

/// Marshals values onto the end of a buffer, little-endian unless made big-endian (for tests).
pub(crate) struct Encoder<'a> {
    out: &'a mut Vec<u8>,
    /// Where offset 0 of the message (or body) is in `out`.
    base: usize,
    depth: usize,
    big_endian: bool,
}

impl<'a> Encoder<'a> {
    /// An encoder whose offsets count from `out[base]`.
    pub(crate) fn new(out: &'a mut Vec<u8>, base: usize) -> Self {
        Self {
            out,
            base,
            depth: 0,
            big_endian: false,
        }
    }

    /// An encoder that marshals big-endian, so tests can build what a big-endian peer sends.
    #[cfg(feature = "testing")]
    pub(crate) fn big_endian(out: &'a mut Vec<u8>, base: usize) -> Self {
        Self {
            big_endian: true,
            ..Self::new(out, base)
        }
    }

    fn bytes<const N: usize>(&self, le: [u8; N]) -> [u8; N] {
        let mut b = le;
        if self.big_endian {
            b.reverse();
        }
        b
    }

    /// Pads with zeros to a multiple of `n`.
    pub(crate) fn align(&mut self, n: usize) {
        let pos = self.out.len() - self.base;
        let padded = pos.next_multiple_of(n);
        self.out.resize(self.base + padded, 0);
    }

    fn enter(&mut self) -> Result<(), DbusError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(DbusError::TooDeep(MAX_DEPTH));
        }
        Ok(())
    }

    fn u32(&mut self, v: u32) {
        self.align(4);
        let b = self.bytes(v.to_le_bytes());
        self.out.extend_from_slice(&b);
    }

    fn string(&mut self, s: &str) -> Result<(), DbusError> {
        if s.contains('\0') {
            return Err(DbusError::InvalidValue("a string holding NUL"));
        }
        let len =
            u32::try_from(s.len()).map_err(|_| too_large("string length", s.len(), MAX_MESSAGE))?;
        self.u32(len);
        self.out.extend_from_slice(s.as_bytes());
        self.out.push(0);
        Ok(())
    }

    fn signature(&mut self, s: &str) -> Result<(), DbusError> {
        parse_types(s)?;
        // A valid signature is at most 255 bytes.
        let len = u8::try_from(s.len())
            .map_err(|_| DbusError::InvalidValue("a signature over 255 bytes"))?;
        self.out.push(len);
        self.out.extend_from_slice(s.as_bytes());
        self.out.push(0);
        Ok(())
    }

    /// Marshals `v` as type `t`.
    pub(crate) fn value(&mut self, t: &Type, v: &Value) -> Result<(), DbusError> {
        match (t, v) {
            (Type::Byte, Value::Byte(x)) => self.out.push(*x),
            (Type::Bool, Value::Bool(x)) => self.u32(u32::from(*x)),
            (Type::I16, Value::I16(x)) => self.fixed(&self.bytes(x.to_le_bytes())),
            (Type::U16, Value::U16(x)) => self.fixed(&self.bytes(x.to_le_bytes())),
            (Type::I32, Value::I32(x)) => self.fixed(&self.bytes(x.to_le_bytes())),
            (Type::U32, Value::U32(x)) => self.u32(*x),
            (Type::I64, Value::I64(x)) => self.fixed(&self.bytes(x.to_le_bytes())),
            (Type::U64, Value::U64(x)) => self.fixed(&self.bytes(x.to_le_bytes())),
            (Type::F64, Value::F64(x)) => self.fixed(&self.bytes(x.to_le_bytes())),
            (Type::Str, Value::Str(s)) => self.string(s)?,
            (Type::Path, Value::Path(p)) => {
                if !is_object_path(p) {
                    return Err(DbusError::InvalidValue("an invalid object path"));
                }
                self.string(p)?;
            }
            (Type::Sig, Value::Sig(s)) => self.signature(s)?,
            (Type::Array(element), Value::Bytes(bytes)) if **element == Type::Byte => {
                self.array(1, bytes.len(), |enc| {
                    enc.out.extend_from_slice(bytes);
                    Ok(())
                })?;
            }
            (Type::Array(element), Value::Array(sig, items))
                if **element != Type::Byte && sig.as_str() == element.signature() =>
            {
                self.array(element.alignment(), items.len(), |enc| {
                    items.iter().try_for_each(|item| enc.value(element, item))
                })?;
            }
            (Type::Dict(key_type, value_type), Value::Dict(key_sig, value_sig, entries))
                if key_sig.as_str() == key_type.signature()
                    && value_sig.as_str() == value_type.signature() =>
            {
                self.array(8, entries.len(), |enc| {
                    entries.iter().try_for_each(|(key, value)| {
                        enc.enter()?;
                        enc.align(8);
                        enc.value(key_type, key)?;
                        enc.value(value_type, value)?;
                        enc.depth -= 1;
                        Ok(())
                    })
                })?;
            }
            (Type::Struct(fields), Value::Struct(values)) if fields.len() == values.len() => {
                self.enter()?;
                self.align(8);
                for (field, value) in fields.iter().zip(values) {
                    self.value(field, value)?;
                }
                self.depth -= 1;
            }
            (Type::Variant, Value::Variant(inner)) => {
                self.enter()?;
                let sig = inner.signature()?;
                let types = sig.types()?;
                let [inner_type] = types.as_slice() else {
                    return Err(DbusError::TypeMismatch(sig.as_str().to_owned()));
                };
                self.signature(sig.as_str())?;
                self.value(inner_type, inner)?;
                self.depth -= 1;
            }
            _ => return Err(DbusError::TypeMismatch(t.signature())),
        }
        Ok(())
    }

    /// A fixed-size value aligned to its own size.
    fn fixed(&mut self, bytes: &[u8]) {
        self.align(bytes.len());
        self.out.extend_from_slice(bytes);
    }

    /// An array: its byte length, padding to the element alignment, then the elements `body` writes.
    fn array(
        &mut self,
        element_alignment: usize,
        count: usize,
        body: impl FnOnce(&mut Self) -> Result<(), DbusError>,
    ) -> Result<(), DbusError> {
        if count > MAX_ARRAY {
            return Err(too_large("array element count", count, MAX_ARRAY));
        }
        self.enter()?;
        self.u32(0);
        let length_at = self.out.len() - 4;
        self.align(element_alignment);
        let start = self.out.len();
        body(self)?;
        let len = self.out.len() - start;
        if len > MAX_MESSAGE {
            return Err(too_large("array length", len, MAX_MESSAGE));
        }
        let len = u32::try_from(len).map_err(|_| too_large("array length", len, MAX_MESSAGE))?;
        let len_bytes = self.bytes(len.to_le_bytes());
        if let Some(slot) = self.out.get_mut(length_at..length_at + 4) {
            slot.copy_from_slice(&len_bytes);
        }
        self.depth -= 1;
        Ok(())
    }
}
