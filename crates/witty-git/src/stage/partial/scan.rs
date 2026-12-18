//! A bounded streaming reader for Git's single-file unified byte diff.
//! Count lines from the headers, so literal "---" or "+++" content stays part of the hunk.

use witty_core::git::write::Problem;

pub(super) const EOF: &[u8] = b"\\ No newline at end of file\n";

pub(super) struct Row<'a> {
    pub index: u32,
    pub hunk: u32,
    pub sign: u8,
    pub number: u32,
    pub text: &'a [u8],
    pub eof: bool,
}

#[derive(Default)]
pub(super) struct Metadata<'a> {
    pub created: Option<&'a [u8]>,
    pub deleted: Option<&'a [u8]>,
}

impl<'a> Metadata<'a> {
    fn mode(&mut self, line: &'a [u8]) -> Result<(), Problem> {
        if line.starts_with(b"index ")
            || [
                b"new file mode ".as_slice(),
                b"deleted file mode ",
                b"old mode ",
                b"new mode ",
            ]
            .iter()
            .any(|p| line.starts_with(p))
        {
            let value = line.rsplit(|b| *b == b' ').next().ok_or_else(unsupported)?;
            if line.starts_with(b"index ") && value.contains(&b'.') {
                return Ok(());
            }
            if !matches!(value, b"100644" | b"100755") {
                return Err(Problem::new("Partial changes require a regular text file."));
            }
            if line.starts_with(b"new file mode ") {
                self.created = Some(value);
            }
            if line.starts_with(b"deleted file mode ") {
                self.deleted = Some(value);
            }
        }
        Ok(())
    }
}

fn unsupported() -> Problem {
    Problem::new("This diff cannot be safely split. Review a complete single-file text diff.")
}

#[derive(Default)]
struct Side {
    line: u32,
    remaining: u32,
}

impl Side {
    fn new(value: &[u8]) -> Result<Self, Problem> {
        let mut parts = std::str::from_utf8(value)
            .map_err(|_| unsupported())?
            .split(',');
        let line = parts
            .next()
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or_else(unsupported)?;
        let remaining = parts
            .next()
            .unwrap_or("1")
            .parse::<u32>()
            .map_err(|_| unsupported())?;
        if parts.next().is_some()
            || line.checked_add(remaining).is_none()
            || (line == 0 && remaining != 0)
        {
            return Err(unsupported());
        }
        Ok(Self { line, remaining })
    }
    fn take(&mut self) -> Result<u32, Problem> {
        self.remaining = self.remaining.checked_sub(1).ok_or_else(unsupported)?;
        self.line += 1;
        Ok(self.line - 1)
    }
}

fn ranges(line: &[u8]) -> Result<(Side, Side), Problem> {
    let mut parts = line
        .strip_prefix(b"@@ -")
        .ok_or_else(unsupported)?
        .split(|b| *b == b' ');
    let old = parts.next().ok_or_else(unsupported)?;
    let new = parts
        .next()
        .and_then(|p| p.strip_prefix(b"+"))
        .ok_or_else(unsupported)?;
    if parts.next() != Some(b"@@") {
        return Err(unsupported());
    }
    Ok((Side::new(old)?, Side::new(new)?))
}

/// Only the full source must contain every line and exactly one hunk.
/// Displayed patches can use different context sizes and whitespace settings.
pub(super) fn walk<'a>(
    patch: &'a [u8],
    full: bool,
    mut visit: impl FnMut(Row<'a>) -> Result<(), Problem>,
) -> Result<Metadata<'a>, Problem> {
    let mut lines = patch
        .split_inclusive(|b| *b == b'\n')
        .enumerate()
        .peekable();
    let mut meta = Metadata::default();
    let mut header = false;
    let mut hunk = None;
    let (mut old, mut new) = (Side::default(), Side::default());
    while let Some((i, raw)) = lines.next() {
        let index = u32::try_from(i).map_err(|_| unsupported())?;
        let line = raw.strip_suffix(b"\n").ok_or_else(unsupported)?;
        if old.remaining == 0 && new.remaining == 0 {
            if line.starts_with(b"@@ ") {
                (old, new) = ranges(line)?;
                if full && (hunk.is_some() || old.line > 1 || new.line > 1) {
                    return Err(unsupported());
                }
                hunk = Some(index);
            } else if hunk.is_some() {
                return Err(unsupported());
            } else {
                if line.starts_with(b"diff --git ") && std::mem::replace(&mut header, true) {
                    return Err(unsupported());
                }
                meta.mode(line)?;
            }
            continue;
        }
        let (sign, text) = if raw == b"\n" {
            (b' ', raw)
        } else {
            (raw[0], &raw[1..])
        };
        let number = match sign {
            b'-' => old.take()?,
            b'+' => new.take()?,
            b' ' => {
                old.take()?;
                new.take()?
            }
            _ => return Err(unsupported()),
        };
        let eof = lines.next_if(|(_, next)| *next == EOF).is_some();
        visit(Row {
            index,
            hunk: hunk.ok_or_else(unsupported)?,
            sign,
            number,
            text,
            eof,
        })?;
    }
    if old.remaining > 0 || new.remaining > 0 || hunk.is_none() {
        return Err(unsupported());
    }
    Ok(meta)
}
