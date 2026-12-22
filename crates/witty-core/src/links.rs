//! Finding links in a line of terminal text and resolving them to targets.
//!
//! Pure string work: no filesystem, no environment. [`detect`] finds the URL or path under a byte offset in one
//! logical line; [`resolve`] turns a detected or OSC 8 link into something the window may open, or a refusal.

use std::ops::Range;

mod all;
mod patterns;
mod resolve;

pub use all::{Hint, quick_select};
pub use patterns::{MAX_QUICK_PATTERN_BYTES, MAX_QUICK_PATTERNS, QuickPatterns};

pub use resolve::{host_is_remote, resolve};

/// The longest URI kept, in bytes; a longer one is dropped.
pub const MAX_URI_BYTES: usize = 4096;

/// A link found in text: its byte range in the line (the text as shown, suffix included) and what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    /// Byte range of the link text in the line.
    pub range: Range<usize>,
    /// Byte range of the token the link was found in, before trailing punctuation and unmatched closers were
    /// trimmed: it holds `range`, and a caller that cut the line checks this against its cut edges.
    pub token: Range<usize>,
    /// What it names.
    pub kind: DetectedKind,
}

/// What a detected link names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetectedKind {
    /// A URL, as written.
    Url(String),
    /// A file path with an optional line and column, suffix removed.
    Path {
        /// The path without an optional `sandbox:` prefix.
        path: String,
        /// The 1-based line.
        line: Option<u32>,
        /// The 1-based column.
        col: Option<u32>,
    },
}

/// A link before resolution: an OSC 8 URI, or text the detector found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawLink {
    /// An OSC 8 URI.
    Uri(String),
    /// A match in plain text.
    Text(DetectedKind),
}

impl RawLink {
    /// Whether this link can name a file. Check the origin of every displayed run before
    /// resolving it, including an absolute path that needs no working directory.
    #[must_use]
    pub fn may_name_file(&self) -> bool {
        match self {
            Self::Text(DetectedKind::Path { .. }) => true,
            Self::Uri(uri) | Self::Text(DetectedKind::Url(uri)) => {
                uri.get(..5)
                    .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
                    || sandbox_path(uri).is_some()
            }
        }
    }
}

/// Where relative paths resolve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Base<'a> {
    /// The folder in effect where the link was printed.
    pub dir: Option<&'a str>,
    /// The text came from another machine, so plain-text paths mean nothing here.
    pub remote: bool,
}

/// A resolved link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// An `http` or `https` URL.
    Url(String),
    /// A local file.
    File {
        /// Absolute, normalised.
        path: String,
        /// The 1-based line.
        line: Option<u32>,
        /// The 1-based column.
        col: Option<u32>,
    },
    /// Shown but never opened.
    Refused(Refusal),
}

/// Why a link is shown but not opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A scheme other than `http`, `https` and `file`.
    Scheme(String),
    /// A `file://` URL naming another machine.
    RemoteHost(String),
}

const URL_SCHEMES: [&str; 3] = ["http://", "https://", "file://"];

const SANDBOX: &str = "sandbox:";

/// Reserve all spellings so even a malformed alias cannot become a relative file.
fn sandbox_prefix(s: &str) -> bool {
    s.get(..SANDBOX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(SANDBOX))
}

/// A literal absolute local path only. Leave encoded names and URI components to `file:`.
fn sandbox_path(s: &str) -> Option<&str> {
    let path = s.strip_prefix(SANDBOX)?;
    (s.len() <= MAX_URI_BYTES
        && path.starts_with('/')
        && !path.starts_with("//")
        && path.len() > 1
        && !path.contains("://")
        && !path
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '%' | '?' | '#' | '\\')))
    .then_some(path)
}

/// Ends a token: whitespace and quote-like characters.
fn ends_token(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>')
}

/// Finds the link covering byte offset `at` in `line`, if any. Linear in the token around `at`: each scan is one pass.
pub fn detect(line: &str, at: usize) -> Option<Detected> {
    let mut work = 0;
    detect_metered(line, at, &mut work)
}

/// [`detect`], adding to `work` one for each loop step and a slice's length for each library search or copy over
/// it, so a test bounds the cost by counting instead of by the clock.
fn detect_metered(line: &str, at: usize, work: &mut usize) -> Option<Detected> {
    if at >= line.len() {
        return None;
    }
    let at = line.floor_char_boundary(at);
    let (ts, te) = bounds(line, at, ends_token, work)?;
    let token = &line[ts..te];
    let alias = alias_start(token, ts, work);
    if let Some(found) = detect_url(token, ts, Some(at), work)
        && alias.is_none_or(|start| found.range.start < start)
    {
        return Some(found);
    }
    if let Some(start) = alias
        && at >= start
    {
        return detect_path(line, start, te, at, work);
    }
    let (ps, pe) = bounds_in(line, ts, te, at, |i, c| path_boundary(line, i, c), work)?;
    detect_path(line, ps, pe, at, work)
}

fn alias_start(token: &str, ts: usize, work: &mut usize) -> Option<usize> {
    // A bracketed authority must never leave an apparently local tail after the
    // closing bracket. Keep the whole alias together, even in `see(sandbox:…)`.
    *work += token.len();
    let openings = token.match_indices(['(', '[', '{']).map(|(i, _)| i + 1);
    std::iter::once(0)
        .chain(openings)
        .find(|&i| {
            *work += 1;
            sandbox_prefix(&token[i..])
        })
        .map(|i| ts + i)
}

/// Brackets and an opening parenthesis (except in a numeric suffix) enclose a path.
fn path_boundary(line: &str, i: usize, c: char) -> bool {
    matches!(c, '[' | ']' | '{' | '}')
        || (c == '(' && !line[i + 1..].starts_with(|d: char| d.is_ascii_digit()))
}

/// The run around `at` bounded by `stop` characters (not including them); `None` if `at` is on one.
fn bounds(
    line: &str,
    at: usize,
    stop: impl Fn(char) -> bool,
    work: &mut usize,
) -> Option<(usize, usize)> {
    bounds_in(line, 0, line.len(), at, |_, c| stop(c), work)
}

fn bounds_in(
    line: &str,
    lo: usize,
    hi: usize,
    at: usize,
    stop: impl Fn(usize, char) -> bool,
    work: &mut usize,
) -> Option<(usize, usize)> {
    let here = line[at..hi].chars().next()?;
    if stop(at, here) {
        return None;
    }
    let mut start = lo;
    for (i, c) in line[lo..at].char_indices().rev() {
        *work += 1;
        if stop(lo + i, c) {
            start = lo + i + c.len_utf8();
            break;
        }
    }
    let mut end = hi;
    for (i, c) in line[at..hi].char_indices() {
        *work += 1;
        if stop(at + i, c) {
            end = at + i;
            break;
        }
    }
    Some((start, end))
}

fn detect_url(token: &str, base: usize, at: Option<usize>, work: &mut usize) -> Option<Detected> {
    // Candidate starts at or before `at`. Only the first and the last are tried (two linear trims), so a token
    // full of schemes costs no more than a token without.
    let mut first = None;
    let mut last = None;
    for scheme in URL_SCHEMES {
        *work += token.len();
        for (s, _) in token.match_indices(scheme) {
            *work += 1;
            if at.is_some_and(|a| s + base > a) {
                break;
            }
            let prev_ok = token[..s]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric());
            if prev_ok {
                first = Some(first.map_or((s, scheme.len()), |f: (usize, usize)| {
                    if s < f.0 { (s, scheme.len()) } else { f }
                }));
                last = Some(last.map_or((s, scheme.len()), |l: (usize, usize)| {
                    if s > l.0 { (s, scheme.len()) } else { l }
                }));
            }
        }
    }
    for (s, scheme_len) in [first, last].into_iter().flatten() {
        let end = s + trim_url_end(&token[s..], work);
        if end - s > scheme_len && at.is_none_or(|a| a < base + end) {
            *work += end - s;
            return Some(Detected {
                range: base + s..base + end,
                token: base + s..base + token.len(),
                kind: DetectedKind::Url(token[s..end].to_owned()),
            });
        }
    }
    None
}

/// The length of `url` after dropping trailing punctuation and closers with no opener inside it. Linear: the
/// bracket counts are taken once and adjusted as characters drop.
fn trim_url_end(url: &str, work: &mut usize) -> usize {
    let mut count = |c: char| {
        *work += url.len();
        url.matches(c).count()
    };
    let (mut round, mut square, mut curly) = (
        (count('('), count(')')),
        (count('['), count(']')),
        (count('{'), count('}')),
    );
    let mut end = url.len();
    while let Some(last) = url[..end].chars().next_back() {
        *work += 1;
        let drop = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' if round.1 > round.0 => {
                round.1 -= 1;
                true
            }
            ']' if square.1 > square.0 => {
                square.1 -= 1;
                true
            }
            '}' if curly.1 > curly.0 => {
                curly.1 -= 1;
                true
            }
            _ => false,
        };
        if !drop {
            break;
        }
        end -= last.len_utf8();
    }
    end
}

fn detect_path(
    line: &str,
    start: usize,
    token_end: usize,
    at: usize,
    work: &mut usize,
) -> Option<Detected> {
    // Trim trailing punctuation, but keep a `(line)` / `(line,col)` suffix. The trim drops no `(`, so the last `(`
    // in the token stays the last one before `end`: it, and where the digits and commas after it end, are found
    // once, not once per `)`.
    let token = &line[start..token_end];
    *work += token.len();
    let suffix = token.rfind('(').map(|o| {
        let after = &token[o + 1..];
        let run = after
            .find(|c: char| !(c.is_ascii_digit() || c == ','))
            .unwrap_or(after.len());
        *work += run + 1;
        (start + o, start + o + 1 + run)
    });
    let mut end = token_end;
    loop {
        *work += 1;
        let last = line[start..end].chars().next_back()?;
        let drop = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | ']' | '}' => true,
            // Only the `)` that ends the run reads the digits, and only once: kept, it ends the trim; dropped, it
            // leaves the run's digits, commas or `(` last.
            ')' => !suffix.is_some_and(|(open, run_end)| {
                run_end == end - 1
                    && open > start
                    && line_col(&line[open + 1..end - 1], work).is_some()
            }),
            _ => false,
        };
        if !drop {
            break;
        }
        end -= last.len_utf8();
    }
    if at >= end {
        return None;
    }
    let text = &line[start..end];
    let (path, line_no, col) = split_suffix(text, work);
    let path = if sandbox_prefix(token) {
        // Check before trimming so a trailing '?' cannot disappear.
        *work += 2 * token.len();
        sandbox_path(token)?;
        path.strip_prefix(SANDBOX)?
    } else {
        path
    };
    if !looks_like_path(path, work) {
        return None;
    }
    *work += path.len();
    Some(Detected {
        range: start..end,
        token: start..token_end,
        kind: DetectedKind::Path {
            path: path.to_owned(),
            line: line_no,
            col,
        },
    })
}

/// `(digits)` or `(digits,digits)` at the end of `s`: the text before it, the line and the column.
fn paren_suffix<'s>(s: &'s str, work: &mut usize) -> Option<(&'s str, u32, Option<u32>)> {
    let inner = s.strip_suffix(')')?;
    *work += inner.len();
    let open = inner.rfind('(')?;
    let (line, col) = line_col(&inner[open + 1..], work)?;
    (open > 0).then_some((&inner[..open], line, col))
}

/// `digits` or `digits,digits`: the line and the column.
fn line_col(s: &str, work: &mut usize) -> Option<(u32, Option<u32>)> {
    *work += s.len();
    match s.split_once(',') {
        Some((l, c)) => Some((number(l, work)?, Some(number(c, work)?))),
        None => Some((number(s, work)?, None)),
    }
}

/// `s` as a `u32` when it is only ASCII digits.
fn number(s: &str, work: &mut usize) -> Option<u32> {
    // One pass to check, one to parse.
    *work += 2 * s.len();
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// Splits `:line`, `:line:col` or `(line[,col])` off the end of `text`.
fn split_suffix<'t>(text: &'t str, work: &mut usize) -> (&'t str, Option<u32>, Option<u32>) {
    if let Some((p, l, c)) = paren_suffix(text, work) {
        return (p, Some(l), c);
    }
    let Some((rest, last)) = colon_number(text, work) else {
        return (text, None, None);
    };
    match colon_number(rest, work) {
        Some((rest2, first)) => (rest2, Some(first), Some(last)),
        None => (rest, Some(last), None),
    }
}

/// `text` before a trailing `:digits`, and the number.
fn colon_number<'t>(text: &'t str, work: &mut usize) -> Option<(&'t str, u32)> {
    *work += text.len();
    let (rest, digits) = text.rsplit_once(':')?;
    Some((rest, number(digits, work)?))
}

/// Abbreviations shaped like a bare name with an extension, compared without case.
const ABBREVIATIONS: [&str; 5] = ["e.g", "i.e", "a.k.a", "n.b", "p.s"];

fn looks_like_path(p: &str, work: &mut usize) -> bool {
    // `contains("://")` and `contains('/')`.
    *work += 2 * p.len();
    if p.is_empty() || p.contains("://") {
        return false;
    }
    // A drive letter then a separator starts a Windows path, which means nothing against a Unix folder.
    if let [drive, b':', b'\\' | b'/', ..] = p.as_bytes()
        && drive.is_ascii_alphabetic()
    {
        return false;
    }
    // `~user/x` names another user's home, which pure code can't look up.
    if p.starts_with('~') && !p.starts_with("~/") {
        return false;
    }
    // A path with a slash, absolute or not, needs a character other than `/` and `.`.
    if p.contains('/') {
        *work += p.len();
        return p != "~/" && p.chars().any(|c| c != '/' && c != '.');
    }
    if ABBREVIATIONS.iter().any(|a| {
        *work += a.len();
        p.eq_ignore_ascii_case(a)
    }) {
        return false;
    }
    // A bare name needs an extension with a letter in it ("README.md", not "3.14").
    *work += p.len();
    match p.rsplit_once('.') {
        Some((stem, ext)) => {
            *work += 2 * ext.len();
            !stem.is_empty()
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
                && ext.chars().any(|c| c.is_ascii_alphabetic())
        }
        None => false,
    }
}

#[cfg(test)]
mod tests;
