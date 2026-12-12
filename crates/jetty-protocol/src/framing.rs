//! Length-prefixed postcard framing: a 4-byte little-endian body length, then the body.
//!
//! Errors are reported as [`io::Error`]: `InvalidData` for oversized frames and undecodable
//! bodies (the postcard error is kept as the source), `UnexpectedEof` for a stream that ends
//! inside a frame. A body that decodes only as far as a capped value over its cap is a cap refusal, told apart from a
//! malformed body by [`cap_refusal`]; either way the whole frame is consumed, so the next message reads in step.
//!
//! Frame caps go by direction: a client writes with [`write_client_msg`] (within [`MAX_CLIENT_FRAME`]), the server
//! with [`write_msg`] (within [`MAX_SERVER_FRAME`]), and a reader reads within the limit its owner sets
//! ([`FrameReader::with_limit`]): [`MAX_HANDSHAKE_FRAME`] until the handshake is done, then the direction's cap.

use crate::caps::{MAX_CLIENT_FRAME, MAX_HANDSHAKE_FRAME, MAX_SERVER_FRAME};
use crate::{CapError, ClientMsg, capped};
use serde::de::{self, DeserializeOwned, Deserializer, Visitor};
use serde::{Serialize, forward_to_deserialize_any};
use std::fmt;
use std::io::{self, Read, Write};

const HEADER: usize = 4;
/// Initial read buffer size.
const INITIAL_CAP: usize = 64 * 1024;
/// Buffers larger than this are shrunk back once drained.
const SHRINK_ABOVE: usize = 1024 * 1024;

fn invalid(msg: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

// The handshake's cap is the smallest: a handshake frame fits either direction's cap.
const _: () =
    assert!(MAX_HANDSHAKE_FRAME <= MAX_CLIENT_FRAME && MAX_CLIENT_FRAME <= MAX_SERVER_FRAME);
// Every cap fits the 4-byte length.
const _: () = assert!(MAX_SERVER_FRAME <= u32::MAX as usize);

/// Writes one frame (length prefix + postcard body) with a single `write_all`, then flushes: what the server
/// writes, within [`MAX_SERVER_FRAME`], the largest frame either direction carries.
///
/// # Errors
/// `InvalidData` if the message cannot be encoded or its body exceeds [`MAX_SERVER_FRAME`], and nothing is
/// written; otherwise any error from the writer.
pub fn write_msg<W: Write, T: Serialize>(w: &mut W, msg: &T) -> io::Result<()> {
    write_frame(w, msg, MAX_SERVER_FRAME)
}

/// Writes one frame as [`write_msg`] does, framing it in `frame`, a buffer the caller keeps across messages: a frame
/// allocates only when it outgrows every frame before it. A buffer grown past 1 MiB is not kept, so one large frame
/// does not hold its memory for good.
///
/// # Errors
/// As [`write_msg`]'s.
pub fn write_msg_reusing<W: Write, T: Serialize>(
    w: &mut W,
    msg: &T,
    frame: &mut Vec<u8>,
) -> io::Result<()> {
    let mut buf = std::mem::take(frame);
    buf.clear();
    buf.extend_from_slice(&[0u8; HEADER]);
    let mut buf = postcard::to_extend(msg, buf).map_err(invalid)?;
    let sent = send_frame(w, &mut buf, MAX_SERVER_FRAME);
    if buf.capacity() <= SHRINK_ABOVE {
        *frame = buf;
    }
    sent
}

/// Writes one client message as [`write_msg`] does, within [`MAX_CLIENT_FRAME`]: what a client writes, so a message
/// the server would drop the connection for is refused here instead.
///
/// # Errors
/// `InvalidData` if the message cannot be encoded or its body exceeds [`MAX_CLIENT_FRAME`], and nothing is
/// written; otherwise any error from the writer.
pub fn write_client_msg<W: Write>(w: &mut W, msg: &ClientMsg) -> io::Result<()> {
    write_frame(w, msg, MAX_CLIENT_FRAME)
}

/// [`write_msg`] within `limit` bytes of body.
fn write_frame<W: Write, T: Serialize>(w: &mut W, msg: &T, limit: usize) -> io::Result<()> {
    let mut frame = postcard::to_extend(msg, vec![0u8; HEADER]).map_err(invalid)?;
    send_frame(w, &mut frame, limit)
}

/// Writes `frame` (a header's room, then a body of at most `limit` bytes) with its length prefix filled in, then
/// flushes.
fn send_frame<W: Write>(w: &mut W, frame: &mut [u8], limit: usize) -> io::Result<()> {
    let body = frame.len() - HEADER;
    if body > limit {
        return Err(invalid(format!(
            "frame of {body} bytes exceeds limit of {limit}"
        )));
    }
    // Every cap is within `u32::MAX` (asserted above); a larger `limit` is refused here, not wrapped.
    let len = u32::try_from(body).map_err(|_| invalid("frame too large"))?;
    frame[..HEADER].copy_from_slice(&len.to_le_bytes());
    w.write_all(frame)?;
    w.flush()
}

/// A frame whose body a capped value refused while it decoded: the message it named (its variant, when the frame's
/// type is an enum) and the refusal. Carried inside an `InvalidData` [`io::Error`]; [`cap_refusal`] finds it.
#[derive(Debug)]
struct CapRefusal {
    message: Option<&'static str>,
    cap: CapError,
}

impl fmt::Display for CapRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.message {
            Some(message) => write!(f, "{message}: {}", self.cap),
            None => write!(f, "{}", self.cap),
        }
    }
}

impl std::error::Error for CapRefusal {}

/// The cap refusal `e` reports, when [`FrameReader::read_msg`] failed because a capped value in the frame was over
/// its cap: the frame was well formed up to it, so a reader may answer it and read on. `None` for any other error,
/// a malformed body included.
#[must_use]
pub fn cap_refusal(e: &io::Error) -> Option<&CapError> {
    e.get_ref()?
        .downcast_ref::<CapRefusal>()
        .map(|refusal| &refusal.cap)
}

/// The name of the message `body` begins with, for a frame of `T`: the variant its leading index names when `T` is an
/// enum (postcard writes the index first, as a varint), from the variant list serde's derive gives `T`.
fn message_name<T: DeserializeOwned>(body: &[u8]) -> Option<&'static str> {
    let (index, _) = postcard::take_from_bytes::<u32>(body).ok()?;
    let Err(Variants(variants)) = T::deserialize(VariantNames) else {
        return None;
    };
    variants.get(usize::try_from(index).ok()?).copied()
}

/// A deserializer that holds no data: it stops an enum's `Deserialize` at its first call, `deserialize_enum`, and
/// returns the variant names serde's derive passes there, in variant-index order.
struct VariantNames;

/// The variant names [`VariantNames`] stopped with; empty for a type that is not an enum.
#[derive(Debug)]
struct Variants(&'static [&'static str]);

impl fmt::Display for Variants {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} variants", self.0.len())
    }
}

impl std::error::Error for Variants {}

impl de::Error for Variants {
    fn custom<M: fmt::Display>(_: M) -> Self {
        Self(&[])
    }
}

impl<'de> Deserializer<'de> for VariantNames {
    type Error = Variants;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Variants> {
        Err(Variants(&[]))
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        variants: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Variants> {
        Err(Variants(variants))
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit
        unit_struct newtype_struct seq tuple tuple_struct map struct identifier ignored_any
    }
}

/// Reassembles frames from a byte stream that may split or merge them arbitrarily.
///
/// The internal buffer is reused across frames and grows only to the largest frame seen, which is at most the
/// reader's limit.
#[derive(Debug)]
pub struct FrameReader<R> {
    inner: R,
    buf: Vec<u8>,
    /// Start of unconsumed bytes in `buf`.
    pos: usize,
    /// End of valid bytes in `buf`.
    filled: usize,
    /// Largest frame body read.
    limit: usize,
}

impl<R: Read> FrameReader<R> {
    /// Wraps `inner`, reading frames up to [`MAX_SERVER_FRAME`], the largest either direction carries.
    pub fn new(inner: R) -> Self {
        Self::with_limit(inner, MAX_SERVER_FRAME)
    }

    /// Wraps `inner`, reading frames up to `limit` bytes: [`MAX_HANDSHAKE_FRAME`] while the handshake runs.
    pub fn with_limit(inner: R, limit: usize) -> Self {
        Self {
            inner,
            buf: vec![0; INITIAL_CAP],
            pos: 0,
            filled: 0,
            limit,
        }
    }

    /// Reads later frames up to `limit` bytes: the direction's cap once the handshake is done.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    /// The underlying reader.
    pub fn get_ref(&self) -> &R {
        &self.inner
    }

    /// Reads the next message. `Ok(None)` on clean EOF at a frame boundary.
    ///
    /// # Errors
    /// `UnexpectedEof` on EOF mid-frame; `InvalidData` if the length prefix exceeds
    /// the reader's limit (checked before any allocation) or the body does not decode as `T`
    /// ([`cap_refusal`] tells a capped value over its cap from a malformed body; the frame is consumed either way);
    /// otherwise any error from the reader.
    pub fn read_msg<T: DeserializeOwned>(&mut self) -> io::Result<Option<T>> {
        if !self.fill(HEADER)? {
            return Ok(None);
        }
        let h = &self.buf[self.pos..self.pos + HEADER];
        let len = u32::from_le_bytes([h[0], h[1], h[2], h[3]]) as usize;
        if len > self.limit {
            return Err(invalid(format!(
                "frame of {len} bytes exceeds limit of {}",
                self.limit
            )));
        }
        if !self.fill(HEADER + len)? {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let body = &self.buf[self.pos + HEADER..self.pos + HEADER + len];
        capped::clear_refusal();
        let decoded = postcard::take_from_bytes::<T>(body);
        let refused = capped::take_refusal();
        let msg = match decoded {
            Ok((msg, [])) => Ok(msg),
            Ok(_) => Err(invalid("trailing bytes after message")),
            Err(e) => Err(match refused {
                Some(cap) => invalid(CapRefusal {
                    message: message_name::<T>(body),
                    cap,
                }),
                None => invalid(e),
            }),
        };
        self.pos += HEADER + len;
        if self.pos == self.filled {
            self.pos = 0;
            self.filled = 0;
            if self.buf.len() > SHRINK_ABOVE {
                self.buf = vec![0; INITIAL_CAP];
            }
        }
        msg.map(Some)
    }

    /// Reads until at least `n` unconsumed bytes are buffered. Returns `false` on EOF with
    /// nothing buffered; `UnexpectedEof` on EOF with a partial frame.
    fn fill(&mut self, n: usize) -> io::Result<bool> {
        while self.filled - self.pos < n {
            if self.pos + n > self.buf.len() {
                self.buf.copy_within(self.pos..self.filled, 0);
                self.filled -= self.pos;
                self.pos = 0;
                if n > self.buf.len() {
                    self.buf.resize(n, 0);
                }
            }
            match self.inner.read(&mut self.buf[self.filled..]) {
                Ok(0) if self.filled == self.pos => return Ok(false),
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(k) => self.filled += k,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
