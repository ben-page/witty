//! Map an introducing line back to the parent with a zero-context diff of the two blobs.

use std::ops::Range;

use crate::read::RECORD_BYTES;
use crate::runner::{Output, Run};
use witty_core::git::Failure;
use witty_core::git::explore::{Anchor, Entry, MAX_BLOB, Version};

impl Run<'_> {
    pub(super) fn parent_line(
        &self,
        parent: &Entry,
        source: &Version,
        line: u32,
    ) -> Result<(u32, Anchor), Failure> {
        let source = self.lookup(&source.at, &source.path)?;
        let size = source.size.ok_or(Failure::Invalid)?;
        if line == 0 || u64::from(line) > size {
            return Err(Failure::Invalid);
        }
        if source.oid == parent.oid {
            return Ok((line, Anchor::Matched));
        }
        if size.max(parent.size.ok_or(Failure::Invalid)?) > MAX_BLOB as u64 {
            return Ok((line, Anchor::Limited));
        }
        // Diff the blobs themselves. A change of name cannot turn this comparison into
        // separate deletion and addition hunks, even below Git's similarity threshold.
        let out = self.run(
            &[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--text",
                "--unified=0",
                "--inter-hunk-context=0",
                "--diff-algorithm=myers",
                "--no-indent-heuristic",
                &parent.oid,
                &source.oid,
                "--",
            ],
            RECORD_BYTES,
        )?;
        relocate(&out, line)
    }
}

/// Normalize unified hunk positions to zero-based half-open intervals. An empty
/// range already counts the preceding lines, while a nonempty one starts at 1.
fn span(token: &[u8]) -> Result<Range<u32>, Failure> {
    let text = std::str::from_utf8(token).map_err(|_| Failure::Read)?;
    let (first, count) = text.split_once(',').unwrap_or((text, "1"));
    let count = count.parse::<u32>().map_err(|_| Failure::Read)?;
    let start = first
        .parse::<u32>()
        .map_err(|_| Failure::Read)?
        .checked_sub(u32::from(count != 0))
        .ok_or(Failure::Read)?;
    Ok(start..start.checked_add(count).ok_or(Failure::Read)?)
}

fn relocate(out: &Output, line: u32) -> Result<(u32, Anchor), Failure> {
    let target = line.checked_sub(1).ok_or(Failure::Invalid)?;
    let (mut old_end, mut new_end) = (0, 0);
    for header in out
        .bytes
        .split_inclusive(|&b| b == b'\n')
        .filter_map(|row| row.strip_suffix(b"\n")?.strip_prefix(b"@@ -"))
    {
        let mut words = header.split(|&b| b == b' ');
        let old = span(words.next().ok_or(Failure::Read)?)?;
        let new = span(
            words
                .next()
                .and_then(|w| w.strip_prefix(b"+"))
                .ok_or(Failure::Read)?,
        )?;
        if words.next() != Some(b"@@".as_slice())
            || old.start < old_end
            || new.start < new_end
            || old.start - old_end != new.start - new_end
        {
            return Err(Failure::Read);
        }
        if target < new.start {
            return Ok((old.start - (new.start - target) + 1, Anchor::Matched));
        }
        if target < new.end {
            // In a replacement keep the offset within the old block. An insertion has
            // no old block, so use the nearer neighbour and clamp at the file boundary.
            let offset = target - new.start;
            let nearest = if !old.is_empty() {
                old.start.saturating_add(offset).min(old.end - 1)
            } else if offset < new.end - target {
                old.start.saturating_sub(1)
            } else {
                old.start
            };
            return Ok((nearest.saturating_add(1), Anchor::Nearest));
        }
        old_end = old.end;
        new_end = new.end;
    }
    let anchor = if out.cut {
        Anchor::Limited
    } else {
        Anchor::Matched
    };
    Ok((old_end.saturating_add(line - new_end), anchor))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(headers: &str, line: u32, cut: bool) -> Result<(u32, Anchor), Failure> {
        relocate(
            &Output {
                bytes: headers.as_bytes().to_vec(),
                cut,
            },
            line,
        )
    }

    #[test]
    fn zero_width_ranges_and_replacements_use_git_line_conventions() {
        let changes = "@@ -0,0 +1,2 @@\n@@ -5,2 +6,0 @@\n@@ -10 +10,3 @@ function\n";
        assert_eq!(map(changes, 1, false), Ok((1, Anchor::Nearest)));
        assert_eq!(map(changes, 3, false), Ok((1, Anchor::Matched)));
        assert_eq!(map(changes, 6, false), Ok((4, Anchor::Matched)));
        assert_eq!(map(changes, 7, false), Ok((7, Anchor::Matched)));
        assert_eq!(map(changes, 10, false), Ok((10, Anchor::Nearest)));
        assert_eq!(map(changes, 12, false), Ok((10, Anchor::Nearest)));
        assert_eq!(map(changes, 13, false), Ok((11, Anchor::Matched)));
        let insertion = "@@ -1,0 +2,2 @@\n";
        assert_eq!(map(insertion, 2, false), Ok((1, Anchor::Nearest)));
        assert_eq!(map(insertion, 3, false), Ok((2, Anchor::Nearest)));
    }

    #[test]
    fn incomplete_output_never_promises_a_match_beyond_the_last_known_hunk() {
        let partial = "@@ -3 +3,2 @@\n+@@ -9 +8 @@\n@@ -5";
        assert_eq!(map(partial, 1, true), Ok((1, Anchor::Matched)));
        assert_eq!(map(partial, 8, true), Ok((7, Anchor::Limited)));
        assert_eq!(map("@@ -3 +4 @@\n", 1, false), Err(Failure::Read));
        assert_eq!(map("@@ -0 +0 @@\n", 1, false), Err(Failure::Read));
    }
}
