//! Keyboard hints scan a whole line. Keep each token's URL and alias searches linear
//! even when a single token contains many paths between brackets.

use super::{Detected, alias_start, detect_path, detect_url, ends_token, path_boundary};
use std::net::{IpAddr, SocketAddrV4};
use std::ops::Range;

/// A candidate for quick select. Only a link can go through link resolution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hint {
    /// A path or URL, still subject to the usual origin and scheme checks.
    Link(Detected),
    /// A revision or IP address. Copy the displayed bytes without opening them.
    Copy {
        /// The bytes to copy.
        range: Range<usize>,
        /// Original token, so the caller can reject a clipped edge.
        token: Range<usize>,
    },
}

/// Yields non-overlapping hints in display order, with the same byte offsets
/// and token boundaries as [`super::detect`]. Stop the iterator at the hint limit.
/// Callers must still reject cut tokens and resolve each target against its original rows.
pub fn quick_select(line: &str) -> impl Iterator<Item = Hint> + '_ {
    runs(line, 0..line.len(), |_, c| ends_token(c)).flat_map(|span| in_token(line, span))
}

fn in_token(line: &str, span: Range<usize>) -> impl Iterator<Item = Hint> + '_ {
    let token = &line[span.clone()];
    let alias = alias_start(token, span.start, &mut 0);
    let url = detect_url(token, span.start, None, &mut 0)
        .filter(|d| alias.is_none_or(|start| d.range.start < start));
    // The first URL or sandbox alias claims the rest of the token even on refusal.
    // In particular, a bracketed host must never expose an apparent local path.
    let end = url
        .as_ref()
        .map(|d| d.range.start)
        .or(alias)
        .unwrap_or(span.end);
    let tail = url.or_else(|| {
        let start = alias?;
        detect_path(line, start, span.end, start, &mut 0)
    });
    runs(line, span, |i, c| path_boundary(line, i, c))
        .take_while(move |part| part.end <= end)
        .filter_map(move |part| {
            detect_path(line, part.start, part.end, part.start, &mut 0)
                .map(Hint::Link)
                .or_else(|| copy_hint(line, part))
        })
        .chain(tail.map(Hint::Link))
}

fn copy_hint(line: &str, token: Range<usize>) -> Option<Hint> {
    let text = line[token.clone()].trim_end_matches(['.', ',', ';', ')', '!', '?']);
    // A final colon can be part of an IPv6 address. Only split a validated IPv4 socket.
    let value = if text.parse::<SocketAddrV4>().is_ok() {
        text.split_once(':')?.0
    } else if text.parse::<IpAddr>().is_ok() || is_revision(text) {
        text
    } else {
        return None;
    };
    Some(Hint::Copy {
        range: token.start..token.start + value.len(),
        token,
    })
}

/// Use the common short form through a full object ID. Avoid ordinary decimal counters.
fn is_revision(text: &str) -> bool {
    (7..=64).contains(&text.len())
        && text.bytes().all(|b| b.is_ascii_hexdigit())
        && text.bytes().any(|b| b.is_ascii_alphabetic())
}

/// Nonempty runs between delimiters, indexed relative to the original line.
fn runs(
    line: &str,
    span: Range<usize>,
    boundary: impl Fn(usize, char) -> bool,
) -> impl Iterator<Item = Range<usize>> {
    let mut start = span.start;
    line[span.clone()]
        .char_indices()
        .filter_map(move |(i, c)| {
            let at = span.start + i;
            boundary(at, c).then_some((at, at + c.len_utf8()))
        })
        .chain([(span.end, span.end)])
        .filter_map(move |(end, next)| {
            let run = start..end;
            start = next;
            (!run.is_empty()).then_some(run)
        })
}
