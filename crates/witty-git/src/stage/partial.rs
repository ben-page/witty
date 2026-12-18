//! Convert displayed hunk and line selections to exact byte patches.
//! `scan` parses unified ranges, `align` matches paired edits, `apply` verifies and changes one file and `tests` covers reconstruction.

use std::{collections::BTreeMap, fmt::Write as _};
use witty_core::git::{
    stage::{MAX_PICKS, Selection},
    write::Problem,
};

mod align;
mod apply;
mod scan;
pub(super) use apply::{execute, prepare};
#[cfg(test)]
mod tests;

struct Pick {
    bytes: Vec<u8>,
    count: usize,
}

type Lines<'a> = BTreeMap<(u8, u32), (&'a [u8], bool)>;

/// Resolve visible ordinals to the changed side's absolute line number and content.
/// A stale row, metadata row, duplicate, or over-limit hunk invalidates the entire choice.
fn select<'a>(view: &'a str, selection: &Selection) -> Result<Lines<'a>, Problem> {
    if let Selection::Lines(rows) = selection
        && (rows.len() > MAX_PICKS || !rows.windows(2).all(|w| w[0] < w[1]))
    {
        return Err(Problem::invalid());
    }
    let mut lines = Lines::new();
    scan::walk(view.as_bytes(), false, |r| {
        if r.sign == b' ' {
            return Ok(());
        }
        let selected = match selection {
            Selection::Lines(v) => v.binary_search(&r.index).is_ok(),
            Selection::Hunk(h) => *h == r.hunk,
        };
        if selected {
            if lines.len() >= MAX_PICKS {
                return Err(Problem::new("Select fewer changed lines at once."));
            }
            if lines.insert((r.sign, r.number), (r.text, r.eof)).is_some() {
                return Err(Problem::invalid());
            }
        }
        Ok(())
    })?;
    if lines.is_empty() || matches!(selection,Selection::Lines(v) if lines.len()!=v.len()) {
        return Err(Problem::new(
            "Select changed lines or a hunk header in this diff.",
        ));
    }
    Ok(lines)
}

#[derive(Default)]
struct Body {
    bytes: Vec<u8>,
    counts: [usize; 2],
    eof: [bool; 2],
}

impl Body {
    fn push(&mut self, sign: u8, r: &scan::Row<'_>) -> Result<(), Problem> {
        for (side, excluded) in (*b"+-").into_iter().enumerate() {
            if sign != excluded {
                if self.eof[side] {
                    return Err(Problem::new(
                        "Select both sides of the last line to preserve its missing newline.",
                    ));
                }
                self.counts[side] += 1;
                self.eof[side] = r.eof;
            }
        }
        self.bytes.push(sign);
        self.bytes.extend_from_slice(r.text);
        if r.eof {
            self.bytes.extend_from_slice(scan::EOF);
        }
        Ok(())
    }

    fn finish(self, path: &[u8], meta: &scan::Metadata<'_>) -> Vec<u8> {
        let [old, new] = self.counts;
        let (a, b) = (quote('a', path), quote('b', path));
        let mut output = Vec::new();
        output.extend_from_slice(format!("diff --git {a} {b}\n").as_bytes());
        let from = if let Some(mode) = meta.created.filter(|_| old == 0) {
            output.extend_from_slice(b"new file mode ");
            output.extend_from_slice(mode);
            output.push(b'\n');
            "/dev/null"
        } else {
            &a
        };
        let to = if let Some(mode) = meta.deleted.filter(|_| new == 0) {
            output.extend_from_slice(b"deleted file mode ");
            output.extend_from_slice(mode);
            output.push(b'\n');
            "/dev/null"
        } else {
            &b
        };
        output.extend_from_slice(
            format!(
                "--- {from}\n+++ {to}\n@@ -{},{old} +{},{new} @@\n",
                usize::from(old > 0),
                usize::from(new > 0)
            )
            .as_bytes(),
        );
        output.extend(self.bytes);
        output
    }
}

/// Use Git's quoted-path syntax for every byte, including literal tabs and newlines.
/// Both names are the reviewed index path so reversing a staged edit preserves its rename.
fn quote(side: char, path: &[u8]) -> String {
    let mut quoted = format!("\"{side}/");
    for b in path {
        let _ = write!(quoted, "\\{b:03o}");
    }
    quoted.push('"');
    quoted
}

fn build(
    path: &[u8],
    view: &str,
    full: &[u8],
    selection: &Selection,
    reverse: bool,
) -> Result<Pick, Problem> {
    let mut selected = select(view, selection)?;
    let count = selected.len();
    let pairs = align::pairs(full, &selected)?;
    let mut body = Body::default();
    let keep = if reverse { b'+' } else { b'-' };
    let meta = scan::walk(full, true, |r| {
        if let Some((text, eof)) = selected.remove(&(r.sign, r.number)) {
            if eof != r.eof || String::from_utf8_lossy(r.text).as_bytes() != text {
                return Err(Problem::stale());
            }
            if let Some(other) = pairs.get(&(r.sign, r.number)) {
                if r.sign == keep {
                    let (before, after) = if reverse { (other, &r) } else { (&r, other) };
                    body.push(b'-', before)?;
                    body.push(b'+', after)?;
                }
            } else {
                body.push(r.sign, &r)?;
            }
        } else if r.sign == b' ' || r.sign == keep {
            body.push(b' ', &r)?;
        }
        Ok(())
    })?;
    if !selected.is_empty() {
        return Err(Problem::new(
            "These lines differ in the full patch. Refresh with exact whitespace and select them again.",
        ));
    }
    Ok(Pick {
        bytes: body.finish(path, &meta),
        count,
    })
}
