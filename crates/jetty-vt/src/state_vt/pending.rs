//! The unfinished sequence: what the parser has begun and not finished, written last (decision 1).
//!
//! Its bytes come after every other byte the writer writes, so they change nothing those set; the rest of the
//! sequence, fed to the target after them, finishes it there as in the source. A partial character prints with the
//! pen and at the place written before it; a DCS header hooks the same row (decision 2).

use crate::parser::Parser;

/// Appends the bytes that bring the target's parser to `parser`'s place: nothing at rest.
pub(super) fn write_pending(parser: &Parser, out: &mut Vec<u8>) {
    parser.pending_bytes(out);
}
