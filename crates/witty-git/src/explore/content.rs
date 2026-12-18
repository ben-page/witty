//! Read committed bytes directly, including the target spelling of a symbolic link.
//! Only the selected window becomes display strings.

use crate::runner::Run;
use witty_core::git::explore::{
    Anchor, Content, ContentRequest, Format, Line, MAX_BLOB, MAX_LINE, Version,
};
use witty_core::git::{Failure, MAX_PATCH, label_control};

impl Run<'_> {
    pub(super) fn content(
        &self,
        request: &ContentRequest,
        source: Option<&Version>,
    ) -> Result<Content, Failure> {
        let entry = self.lookup(&request.at, &request.path)?;
        let size = entry.size.ok_or(Failure::Invalid)?;
        let limit = if request.expanded {
            MAX_BLOB
        } else {
            MAX_PATCH
        };
        let out = self.run(&["cat-file", "blob", &entry.oid], limit)?;
        let mut page = Content {
            request: request.clone(),
            mode: entry.mode,
            size,
            format: classify(&out.bytes),
            first: 1,
            total: 0,
            lines: Vec::new(),
            incomplete: out.cut,
            anchor: Anchor::Requested,
        };
        if page.format != Format::Text || out.bytes.is_empty() {
            return Ok(page);
        }
        let rows = out.bytes.split_inclusive(|b| *b == b'\n');
        let total = rows.clone().count();
        page.total = u32::try_from(total).map_err(|_| Failure::Read)?;
        if let Some(source) = source {
            (page.request.line, page.anchor) = self.parent_line(&entry, source, request.line)?;
            if page.request.line > page.total {
                if out.cut {
                    page.anchor = Anchor::Limited;
                } else {
                    page.request.line = page.total;
                    page.anchor = Anchor::Nearest;
                }
            }
        }
        let window = page.request.window(total);
        page.first = u32::try_from(window.start + 1).map_err(|_| Failure::Read)?;
        for raw in rows.skip(window.start).take(window.len()) {
            let text = display(raw, &mut page.incomplete);
            page.lines.push(Line { text, origin: None });
        }
        // Even a short line range makes Git load the file for blame.
        if request.blame && size <= MAX_BLOB as u64 {
            self.annotate(&mut page)?;
        }
        Ok(page)
    }
}

fn classify(raw: &[u8]) -> Format {
    if [
        b"\x89PNG\r\n\x1a\n".as_slice(),
        b"\xff\xd8\xff",
        b"GIF87a",
        b"GIF89a",
        b"II*\0",
        b"MM\0*",
        b"\0\0\x01\0",
    ]
    .iter()
    .any(|signature| raw.starts_with(signature))
        || (raw.starts_with(b"RIFF") && raw.get(8..12) == Some(b"WEBP"))
        || raw.get(4..12) == Some(b"ftypavif")
        || (raw.starts_with(b"BM") && raw.get(6..10) == Some(&[0; 4]))
    {
        Format::Image
    } else if raw.contains(&0) {
        Format::Binary
    } else {
        Format::Text
    }
}

fn display(raw: &[u8], cut: &mut bool) -> String {
    let raw = raw
        .strip_suffix(b"\n")
        .map_or(raw, |line| line.strip_suffix(b"\r").unwrap_or(line));
    let mut text = String::with_capacity(raw.len().min(MAX_LINE));
    for c in String::from_utf8_lossy(raw).chars() {
        match c {
            '\t' => text.push_str("    "),
            c if label_control(c) => text.push('\u{fffd}'),
            c => text.push(c),
        }
        if text.len() > MAX_LINE {
            text.truncate(text.floor_char_boundary(MAX_LINE));
            *cut = true;
            break;
        }
    }
    text
}
