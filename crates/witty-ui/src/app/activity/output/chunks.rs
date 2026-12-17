//! An output's text split into chunks: runs of whole lines up to
//! [`CHUNK_BYTES`], a longer line on its own, and a line longer than
//! [`LINE_CUT_BYTES`] cut (after a space when one is near the cut). The split
//! reads only the text, so a new width splits nothing again.

use std::ops::Range;

/// Most bytes in one chunk: a few views' worth of lines at the panel's
/// widths, so a frame lays out one to three.
pub(super) const CHUNK_BYTES: usize = 1024;
/// A line longer than this is cut into chunks: far longer than any line a
/// log or a command prints, so every such line wraps as it would whole.
pub(super) const LINE_CUT_BYTES: usize = 16 * 1024;
/// How far before the cut a space is looked for, to cut after it.
pub(super) const CUT_LOOK_BACK: usize = 256;

/// A run of whole lines of an output, or a piece of a line longer than
/// [`LINE_CUT_BYTES`].
pub(super) struct Chunk {
    /// Its bytes in the whole text. The newline between two chunks is in
    /// neither.
    pub(super) bytes: Range<usize>,
    /// Its lines' lengths, in the line lengths [`split`] returns.
    pub(super) lines: Range<usize>,
}

/// Splits `text` into chunks and its lines' lengths in characters (the
/// newline not counted; a line cut between two chunks counts once in each).
pub(super) fn split(text: &str) -> (Vec<Chunk>, Vec<u32>) {
    let count = |s: &str| u32::try_from(s.chars().count()).unwrap_or(u32::MAX);
    let mut chunks = Vec::new();
    let mut line_chars = Vec::new();
    // The open chunk's first byte and first line; the next line's first byte.
    let (mut start, mut first, mut at) = (0, 0, 0);
    loop {
        let eol = text[at..].find('\n').map_or(text.len(), |i| at + i);
        if at > start && eol - start > CHUNK_BYTES {
            // The line does not fit: the chunk ends before its newline.
            chunks.push(Chunk {
                bytes: start..at - 1,
                lines: first..line_chars.len(),
            });
            (start, first) = (at, line_chars.len());
        }
        if eol - start > LINE_CUT_BYTES {
            let cut = line_cut(text, start);
            line_chars.push(count(&text[start..cut]));
            chunks.push(Chunk {
                bytes: start..cut,
                lines: first..line_chars.len(),
            });
            (start, first, at) = (cut, line_chars.len(), cut);
            continue;
        }
        line_chars.push(count(&text[at..eol]));
        if eol == text.len() {
            chunks.push(Chunk {
                bytes: start..eol,
                lines: first..line_chars.len(),
            });
            return (chunks, line_chars);
        }
        at = eol + 1;
    }
}

/// Where a line starting at byte `start` of `text`, longer than
/// [`LINE_CUT_BYTES`], is cut: after the last whitespace in the
/// [`CUT_LOOK_BACK`] bytes before the cut, or else at the character boundary
/// at or before it.
fn line_cut(text: &str, start: usize) -> usize {
    let floor = |mut i: usize| {
        while !text.is_char_boundary(i) {
            i -= 1;
        }
        i
    };
    let limit = floor(start + LINE_CUT_BYTES);
    let from = floor(limit - CUT_LOOK_BACK);
    text[from..limit]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(limit, |(i, c)| from + i + c.len_utf8())
}
