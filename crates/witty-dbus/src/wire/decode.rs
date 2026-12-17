//! The unmarshalling [`Decoder`]: untrusted bytes to values, every length checked before it is used.

use super::too_large;
use crate::message::{MAX_ARRAY, MAX_MESSAGE, MAX_VALUES};
use crate::value::{MAX_DEPTH, Type, is_object_path};
use crate::{DbusError, Signature, Value};

/// Unmarshals values from untrusted bytes. Offsets count from `buf[0]`, the start of the message (or body).
pub(crate) struct Decoder<'a> {
    buf: &'a [u8],
    pos: usize,
    big_endian: bool,
    depth: usize,
    /// How many more values this decoder may build (the decode budget, [`MAX_VALUES`] per message).
    pub(super) values_left: usize,
}

impl<'a> Decoder<'a> {
    /// A decoder reading `buf` from offset `pos`.
    pub(crate) fn new(buf: &'a [u8], pos: usize, big_endian: bool) -> Self {
        Self {
            buf,
            pos,
            big_endian,
            depth: 0,
            values_left: MAX_VALUES,
        }
    }

    /// How many more values this decoder may build.
    pub(crate) fn values_left(&self) -> usize {
        self.values_left
    }

    /// The current offset.
    pub(crate) fn pos(&self) -> usize {
        self.pos
    }

    /// An error unless every byte was read.
    pub(crate) fn finish(&self) -> Result<(), DbusError> {
        if self.pos == self.buf.len() {
            Ok(())
        } else {
            Err(DbusError::Malformed("bytes left over after the values"))
        }
    }

    /// The next `n` bytes; `n` is checked against what remains before anything is read.
    fn take(&mut self, n: usize) -> Result<&'a [u8], DbusError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or(DbusError::Truncated("a length past the end"))?;
        let bytes = self
            .buf
            .get(self.pos..end)
            .ok_or(DbusError::Truncated("a value runs past the end"))?;
        self.pos = end;
        Ok(bytes)
    }

    /// Skips padding to a multiple of `n`; the padding must be present and zero.
    pub(crate) fn align(&mut self, n: usize) -> Result<(), DbusError> {
        let padding = self.pos.next_multiple_of(n) - self.pos;
        if self.take(padding)?.iter().any(|&b| b != 0) {
            return Err(DbusError::Malformed("non-zero padding"));
        }
        Ok(())
    }

    fn enter(&mut self) -> Result<(), DbusError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(DbusError::TooDeep(MAX_DEPTH));
        }
        Ok(())
    }

    /// `N` bytes aligned to `N`, reordered to little-endian for `from_le_bytes`.
    fn fixed<const N: usize>(&mut self) -> Result<[u8; N], DbusError> {
        self.align(N)?;
        let mut bytes: [u8; N] = self
            .take(N)?
            .try_into()
            .map_err(|_| DbusError::Truncated("a value runs past the end"))?;
        if self.big_endian {
            bytes.reverse();
        }
        Ok(bytes)
    }

    pub(crate) fn u32(&mut self) -> Result<u32, DbusError> {
        self.fixed::<4>().map(u32::from_le_bytes)
    }

    /// A string's bytes (`s` or `o`): length, bytes, NUL. The length is bounded by the bytes present.
    fn string(&mut self) -> Result<String, DbusError> {
        let len = self.u32()?;
        let len = usize::try_from(len)
            .map_err(|_| DbusError::Truncated("a string length past the end"))?;
        let bytes = self.take(len)?;
        self.terminated_text(bytes)
    }

    /// A signature (`g`): one length byte, bytes, NUL; validated.
    fn signature(&mut self) -> Result<Signature, DbusError> {
        let [len] = self.fixed::<1>()?;
        let bytes = self.take(usize::from(len))?;
        let text = self.terminated_text(bytes)?;
        Signature::parse(&text).map_err(|e| match e {
            DbusError::UnsupportedType(c) => DbusError::UnsupportedType(c),
            _ => DbusError::Malformed("an invalid signature"),
        })
    }

    fn terminated_text(&mut self, bytes: &[u8]) -> Result<String, DbusError> {
        if self.take(1)? != [0] {
            return Err(DbusError::Malformed("a string without its NUL terminator"));
        }
        if bytes.contains(&0) {
            return Err(DbusError::Malformed("a string holding NUL"));
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|_| DbusError::Malformed("a string that is not UTF-8"))?;
        Ok(text.to_owned())
    }

    /// Unmarshals one value of type `t`, counting it against the budget before reading it.
    pub(crate) fn value(&mut self, t: &Type) -> Result<Value, DbusError> {
        self.values_left = self
            .values_left
            .checked_sub(1)
            .ok_or(DbusError::TooManyValues(MAX_VALUES))?;
        Ok(match t {
            Type::Byte => {
                let [b] = self.fixed()?;
                Value::Byte(b)
            }
            Type::Bool => match self.u32()? {
                0 => Value::Bool(false),
                1 => Value::Bool(true),
                _ => return Err(DbusError::Malformed("a boolean other than 0 or 1")),
            },
            Type::I16 => Value::I16(i16::from_le_bytes(self.fixed()?)),
            Type::U16 => Value::U16(u16::from_le_bytes(self.fixed()?)),
            Type::I32 => Value::I32(i32::from_le_bytes(self.fixed()?)),
            Type::U32 => Value::U32(self.u32()?),
            Type::I64 => Value::I64(i64::from_le_bytes(self.fixed()?)),
            Type::U64 => Value::U64(u64::from_le_bytes(self.fixed()?)),
            Type::F64 => Value::F64(f64::from_le_bytes(self.fixed()?)),
            Type::Str => Value::Str(self.string()?),
            Type::Path => {
                let p = self.string()?;
                if !is_object_path(&p) {
                    return Err(DbusError::Malformed("an invalid object path"));
                }
                Value::Path(p)
            }
            Type::Sig => Value::Sig(self.signature()?.as_str().to_owned()),
            Type::Array(element) if **element == Type::Byte => Value::Bytes(self.bytes()?),
            Type::Array(element) => {
                let items = self.array(element.alignment(), |d| d.value(element))?;
                Value::Array(Signature::of(element), items)
            }
            Type::Dict(key_type, value_type) => {
                let entries = self.array(8, |d| {
                    d.enter()?;
                    d.align(8)?;
                    let key = d.value(key_type)?;
                    let value = d.value(value_type)?;
                    d.depth -= 1;
                    Ok((key, value))
                })?;
                Value::Dict(Signature::of(key_type), Signature::of(value_type), entries)
            }
            Type::Struct(fields) => {
                self.enter()?;
                self.align(8)?;
                let values = fields
                    .iter()
                    .map(|f| self.value(f))
                    .collect::<Result<Vec<_>, _>>()?;
                self.depth -= 1;
                Value::Struct(values)
            }
            Type::Variant => {
                self.enter()?;
                let sig = self.signature()?;
                let types = sig.types()?;
                let [inner] = types.as_slice() else {
                    return Err(DbusError::Malformed(
                        "a variant signature that is not one complete type",
                    ));
                };
                let value = self.value(inner)?;
                self.depth -= 1;
                Value::Variant(Box::new(value))
            }
        })
    }

    /// An `ay`: the byte length, then the bytes. The length is checked against [`MAX_ARRAY`] and against the bytes
    /// present before the bytes are copied, so nothing is allocated from an untrusted length.
    fn bytes(&mut self) -> Result<Vec<u8>, DbusError> {
        let len = usize::try_from(self.u32()?).unwrap_or(usize::MAX);
        if len > MAX_ARRAY {
            return Err(too_large("array element count", len, MAX_ARRAY));
        }
        self.enter()?;
        let bytes = self.take(len)?.to_vec();
        self.depth -= 1;
        Ok(bytes)
    }

    /// An array: the byte length (capped, and bounded by the bytes present), padding to the element alignment,
    /// then elements read by `element` until exactly that many bytes are consumed. Elements are read from a view
    /// that ends where the array does, so none can run past it.
    fn array<T>(
        &mut self,
        element_alignment: usize,
        mut element: impl FnMut(&mut Self) -> Result<T, DbusError>,
    ) -> Result<Vec<T>, DbusError> {
        let len = usize::try_from(self.u32()?).unwrap_or(usize::MAX);
        if len > MAX_MESSAGE {
            return Err(too_large("array length", len, MAX_MESSAGE));
        }
        self.enter()?;
        self.align(element_alignment)?;
        let end = self
            .pos
            .checked_add(len)
            .ok_or(DbusError::Truncated("an array runs past the end"))?;
        let view = self
            .buf
            .get(..end)
            .ok_or(DbusError::Truncated("an array runs past the end"))?;
        let whole = std::mem::replace(&mut self.buf, view);
        let mut items = Vec::new();
        let result = loop {
            if self.pos == end {
                break Ok(());
            }
            if items.len() == MAX_ARRAY {
                break Err(too_large("array element count", MAX_ARRAY + 1, MAX_ARRAY));
            }
            match element(self) {
                Ok(item) => items.push(item),
                Err(e) => break Err(e),
            }
        };
        self.buf = whole;
        result?;
        self.depth -= 1;
        Ok(items)
    }
}
