//! The OSC string buffer.

use super::MAX_OSC_BYTES;

/// A buffer whose capacity above this is returned to [`RELEASED_CAPACITY`] after each string.
const RELEASE_ABOVE: usize = 64 * 1024;
const RELEASED_CAPACITY: usize = 4 * 1024;

// A 16 MiB source encoded once as base64, plus up to 4 KiB of OSC metadata.
// Multipart parts keep the ordinary 1 MiB OSC limit.
const MAX_INLINE_HEADER: usize = b"1337;File=:".len() + 4096;
const MAX_INLINE_BYTES: usize = (16_usize * 1024 * 1024).div_ceil(3) * 4 + MAX_INLINE_HEADER;

// Decoded regular clipboard limit, padded to complete base64 groups.
const MAX_CLIPBOARD_ENCODED: usize = MAX_OSC_BYTES.div_ceil(3) * 4;

/// The bounded OSC buffer. Only an inline File or regular clipboard write may exceed [`MAX_OSC_BYTES`].
#[derive(Debug)]
pub(super) struct OscBuffer {
    bytes: Vec<u8>,
    limit: usize,
    truncated: bool,
    ignored_control: bool,
}

impl OscBuffer {
    pub(super) const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            limit: MAX_OSC_BYTES,
            truncated: false,
            ignored_control: false,
        }
    }

    pub(super) fn clear(&mut self) {
        self.bytes.clear();
        self.limit = MAX_OSC_BYTES;
        self.truncated = false;
        self.ignored_control = false;
    }

    pub(super) fn push(&mut self, byte: u8) {
        if self.truncated {
            return;
        }
        // Classify once, only when the ordinary budget is exhausted.
        if self.bytes.len() == MAX_OSC_BYTES && !self.ignored_control {
            self.limit = if self.bytes.starts_with(b"52;c;") {
                MAX_CLIPBOARD_ENCODED + 5
            } else if self.bytes.starts_with(b"52;;") {
                MAX_CLIPBOARD_ENCODED + 4
            } else if self.is_inline_file() {
                MAX_INLINE_BYTES
            } else {
                MAX_OSC_BYTES
            };
        }
        if self.bytes.len() < self.limit {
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
        self.normalized().starts_with(b"1337;")
    }

    // Dispatch parses a decimal number, including leading zeroes.
    fn normalized(&self) -> &[u8] {
        let n = self.bytes.iter().take_while(|&&b| b == b'0').count();
        &self.bytes[n..]
    }

    /// Reject filtered controls in sensitive data. A control can even split the OSC number.
    pub(super) fn ignored_control(&mut self) {
        self.ignored_control = true;
    }

    /// Preserve rejection when an upgrade interrupts an invalid OSC. A real overflow
    /// needs one extra byte, whereas a filtered control needs its own invalidation.
    pub(super) fn write_pending(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.bytes);
        if self.ignored_control {
            out.push(0);
        }
        if self.truncated {
            out.push(b' ');
        }
    }

    pub(super) fn data(&self) -> &[u8] {
        &self.bytes
    }

    pub(super) fn is_truncated(&self) -> bool {
        self.truncated
            || (self.ignored_control
                && (self.normalized().starts_with(b"52;") || self.is_transfer()))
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
