//! Blame's line porcelain repeats the author and both raw file names on each line.
//! Never substitute the name at the tip when a revision predates a rename.

use crate::parse::{label, oid};
use crate::read::{RECORD_BYTES, literal};
use crate::runner::Run;
use witty_core::git::Failure;
use witty_core::git::explore::{Content, Origin, Version};

impl Run<'_> {
    pub(super) fn annotate(&self, page: &mut Content) -> Result<(), Failure> {
        let range = format!("{},+{}", page.first, page.lines.len());
        let out = self.paths(
            &[
                "blame",
                "--line-porcelain",
                "--no-progress",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color-lines",
                "--no-color-by-age",
                "--ignore-revs-file=",
                "-L",
                &range,
                &page.request.at,
                "--",
            ],
            &[literal(&page.request.path)?],
            RECORD_BYTES,
            false,
        )?;
        let mut lines = out
            .bytes
            .split_inclusive(|&b| b == b'\n')
            .filter_map(|row| row.strip_suffix(b"\n"));
        page.incomplete |= out.cut;
        for (number, row) in (page.first..).zip(&mut page.lines) {
            match origin(&mut lines, number) {
                Ok(Some(value)) => row.origin = Some(Box::new(value)),
                Ok(None) if out.cut => break,
                Ok(None) => return Err(Failure::Read),
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}

/// A truncated record carries no authority. Expect complete, ordered lines starting at -L.
fn origin<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>,
    expected: u32,
) -> Result<Option<Origin>, Failure> {
    let Some(header) = lines.next() else {
        return Ok(None);
    };
    let mut parts = header.split(|&b| b == b' ');
    let id = parts.next().ok_or(Failure::Read)?;
    let mut number = || {
        std::str::from_utf8(parts.next()?)
            .ok()?
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
    };
    let line = number().ok_or(Failure::Read)?;
    if !oid(id) || number() != Some(expected) {
        return Err(Failure::Read);
    }
    let mut author = String::new();
    let mut summary = String::new();
    let mut previous = None;
    let mut name = None;
    for row in lines {
        if row.starts_with(b"\t") {
            return Ok(Some(Origin {
                at: label(id),
                line,
                author,
                summary,
                previous,
                path: name.ok_or(Failure::Read)?,
            }));
        } else if let Some(value) = row.strip_prefix(b"author ") {
            author = label(value);
        } else if let Some(value) = row.strip_prefix(b"summary ") {
            summary = label(value);
        } else if let Some(value) = row.strip_prefix(b"previous ") {
            let split = value.iter().position(|&b| b == b' ').ok_or(Failure::Read)?;
            let parent = &value[..split];
            if !oid(parent) {
                return Err(Failure::Read);
            }
            previous = Some(Version {
                at: label(parent),
                path: path(&value[split + 1..])?,
            });
        } else if let Some(value) = row.strip_prefix(b"filename ") {
            name = Some(path(value)?);
        }
    }
    Ok(None)
}

/// Blame does not offer NUL termination. Handle Git's C-style quoting at the byte level.
fn path(value: &[u8]) -> Result<Vec<u8>, Failure> {
    let Some(quoted) = value.strip_prefix(b"\"") else {
        literal(value)?;
        return Ok(value.to_vec());
    };
    let mut bytes = quoted
        .strip_suffix(b"\"")
        .ok_or(Failure::Read)?
        .iter()
        .copied();
    let mut name = Vec::with_capacity(bytes.len());
    while let Some(byte) = bytes.next() {
        match byte {
            b'"' => return Err(Failure::Read),
            b'\\' => name.push(match bytes.next().ok_or(Failure::Read)? {
                c @ (b'"' | b'\\') => c,
                b'a' => 7,
                b'b' => 8,
                b't' => b'\t',
                b'n' => b'\n',
                b'v' => 11,
                b'f' => 12,
                b'r' => b'\r',
                hi @ b'0'..=b'3' => {
                    let mut octal = || match bytes.next() {
                        Some(c @ b'0'..=b'7') => Ok(c - b'0'),
                        _ => Err(Failure::Read),
                    };
                    (hi - b'0') * 64 + octal()? * 8 + octal()?
                }
                _ => return Err(Failure::Read),
            }),
            c => name.push(c),
        }
    }
    literal(&name)?;
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_names_are_decoded_exactly_and_bad_escapes_are_refused() {
        assert_eq!(path(br#""\012\377\\\"""#), Ok(b"\n\xff\\\"".to_vec()));
        assert_eq!(path(b"space in name"), Ok(b"space in name".to_vec()));
        for invalid in [
            b"\"\\000\"".as_slice(),
            b"\"\\400\"",
            b"\"\\1\"",
            b"\"bad",
            b"\"\\z\"",
            b"../other",
        ] {
            assert!(path(invalid).is_err());
        }
    }
}
