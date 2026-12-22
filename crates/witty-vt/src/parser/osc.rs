//! The OSC string buffer.

use super::MAX_OSC_BYTES;

/// A buffer whose capacity above this is returned to [`RELEASED_CAPACITY`] after each string.
const RELEASE_ABOVE: usize = 64 * 1024;
const RELEASED_CAPACITY: usize = 4 * 1024;

// A 16 MiB source encoded once as base64, plus up to 4 KiB of OSC metadata.
// Multipart parts keep the ordinary 1 MiB OSC limit.
const MAX_INLINE_HEADER: usize = b"1337;File=:".len() + 4096;
const MAX_INLINE_BYTES: usize = (16_usize * 1024 * 1024).div_ceil(3) * 4 + MAX_INLINE_HEADER;

/// The bytes of one bounded OSC string. Only an inline File may exceed [`MAX_OSC_BYTES`].
#[derive(Debug, Default)]
pub(super) struct OscBuffer {
    bytes: Vec<u8>,
    truncated: bool,
}

impl OscBuffer {
    pub(super) const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            truncated: false,
        }
    }

    pub(super) fn clear(&mut self) {
        self.bytes.clear();
        self.truncated = false;
    }

    pub(super) fn push(&mut self, byte: u8) {
        if self.truncated {
            return;
        }
        if self.bytes.len() == MAX_OSC_BYTES && !self.is_inline_file() {
            self.truncated = true;
        } else if self.bytes.len() < MAX_INLINE_BYTES {
            self.bytes.push(byte);
        } else {
            self.truncated = true;
        }
    }

    fn is_inline_file(&self) -> bool {
        let Some(header) = self
            .bytes
            .get(..MAX_INLINE_HEADER)
            .and_then(|h| h.strip_prefix(b"1337;File="))
        else {
            return false;
        };
        header.iter().position(|&b| b == b':').is_some_and(|end| {
            header[..end]
                .split(|&b| b == b';')
                .any(|arg| arg == b"inline=1")
        })
    }

    pub(super) fn is_transfer(&self) -> bool {
        self.bytes.starts_with(b"1337;File") || self.bytes.starts_with(b"1337;MultipartFile")
    }

    pub(super) fn data(&self) -> &[u8] {
        &self.bytes
    }

    pub(super) const fn is_truncated(&self) -> bool {
        self.truncated
    }

    /// Empties the buffer after a string ended, giving back memory a huge string grew.
    pub(super) fn finish(&mut self) {
        self.clear();
        if self.bytes.capacity() > RELEASE_ABOVE {
            self.bytes.shrink_to(RELEASED_CAPACITY);
        }
    }

    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.bytes.capacity()
    }
}
