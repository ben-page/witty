//! The paste check (pure, tested): whether a paste is sent at once or the window asks first, why, and the text the
//! dialog previews.
//!
//! The window supplies the paste mode (`bracketed`: `false` when it holds no view for the target) and the
//! settings; nothing here draws or sends.

use std::fmt::Write as _;

use witty_config::PasteSettings;
use witty_protocol::{MAX_PASTE, WireText};

use crate::input::{PasteError, check_paste};

/// Which paste: the ordinary one, or Paste Raw (literal, control characters kept).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteKind {
    /// The ordinary paste: the final line break is trimmed (when set) and controls are made harmless.
    Plain,
    /// Paste Raw: the text goes as is, and a control in it always asks.
    Raw,
}

/// Why a paste asks first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PasteReason {
    /// Line count of the (trimmed) text; the program has bracketed paste off.
    Lines(usize),
    /// Size in bytes.
    Large(usize),
    /// Total control count and up to five distinct names, first appearance order.
    Controls {
        /// How many control characters the text holds (not distinct ones).
        count: usize,
        /// Up to five distinct names, in order of first appearance.
        names: Vec<&'static str>,
        /// Whether more distinct names than `names` holds appeared.
        more: bool,
    },
}

/// What to do with a paste.
#[derive(Debug, PartialEq)]
pub enum PasteCheck {
    /// Send at once.
    Send(WireText<MAX_PASTE>),
    /// Ask first.
    Ask {
        /// The text to send if the user agrees (trimmed, for an ordinary paste).
        text: WireText<MAX_PASTE>,
        /// Every reason that applies, in the order lines, size, controls.
        reasons: Vec<PasteReason>,
    },
}

/// The most distinct control names a reason lists.
const MAX_NAMES: usize = 5;
/// The preview's cut: lines, then bytes of text.
const PREVIEW_LINES: usize = 200;
const PREVIEW_BYTES: usize = 16 * 1024;

const C0_NAMES: [&str; 32] = [
    "NUL", "Ctrl+A", "Ctrl+B", "Ctrl+C", "Ctrl+D", "Ctrl+E", "Ctrl+F", "Ctrl+G", "Ctrl+H",
    "Ctrl+I", "Ctrl+J", "Ctrl+K", "Ctrl+L", "Ctrl+M", "Ctrl+N", "Ctrl+O", "Ctrl+P", "Ctrl+Q",
    "Ctrl+R", "Ctrl+S", "Ctrl+T", "Ctrl+U", "Ctrl+V", "Ctrl+W", "Ctrl+X", "Ctrl+Y", "Ctrl+Z",
    "ESC", "Ctrl+\\", "Ctrl+]", "Ctrl+^", "Ctrl+_",
];

const C1_NAMES: [&str; 32] = [
    "U+0080", "U+0081", "U+0082", "U+0083", "U+0084", "U+0085", "U+0086", "U+0087", "U+0088",
    "U+0089", "U+008A", "U+008B", "U+008C", "U+008D", "U+008E", "U+008F", "U+0090", "U+0091",
    "U+0092", "U+0093", "U+0094", "U+0095", "U+0096", "U+0097", "U+0098", "U+0099", "U+009A",
    "U+009B", "U+009C", "U+009D", "U+009E", "U+009F",
];

/// The name of `c` if Paste Raw counts it as a control: C0 but tab, `\r` and `\n`, DEL, and C1.
fn control_name(c: char) -> Option<&'static str> {
    match c {
        '\t' | '\r' | '\n' => None,
        '\u{0}'..='\u{1f}' => C0_NAMES.get(usize::try_from(u32::from(c)).ok()?).copied(),
        '\u{7f}' => Some("DEL"),
        '\u{80}'..='\u{9f}' => C1_NAMES
            .get(usize::try_from(u32::from(c) - 0x80).ok()?)
            .copied(),
        _ => None,
    }
}

/// `text` without its final line break, when it ends in exactly one and holds no other.
fn trim_final_break(text: &str) -> &str {
    let body = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .or_else(|| text.strip_suffix('\r'));
    match body {
        Some(b) if !b.contains(['\n', '\r']) => b,
        _ => text,
    }
}

/// The number of lines in `text`: line breaks plus one, `\r\n` being one break. `"ls\n"` is two lines, `ls` and an
/// empty one.
fn line_count(text: &str) -> usize {
    let mut n = 1;
    let mut prev_cr = false;
    for c in text.chars() {
        match c {
            '\n' if !prev_cr => n += 1,
            '\r' => n += 1,
            _ => {}
        }
        prev_cr = c == '\r';
    }
    n
}

/// Trims (Plain only), refuses over `MAX_PASTE`, and decides ([`reasons`]).
///
/// Lines and size count the trimmed text. `bracketed` is the target's paste mode.
///
/// # Errors
/// [`PasteError::TooLarge`] if the text to send is over `MAX_PASTE` bytes.
pub fn check(
    text: &str,
    kind: PasteKind,
    bracketed: bool,
    s: &PasteSettings,
) -> Result<PasteCheck, PasteError> {
    let text = match kind {
        PasteKind::Plain if s.trim_final_line_break => trim_final_break(text),
        PasteKind::Plain | PasteKind::Raw => text,
    };
    let wire = check_paste(text)?;
    let reasons = reasons(text, kind, bracketed, s);
    Ok(if reasons.is_empty() {
        PasteCheck::Send(wire)
    } else {
        PasteCheck::Ask {
            text: wire,
            reasons,
        }
    })
}

/// Every reason `text`, as it stands (nothing is trimmed), asks first: lines, size, controls, in that order. The
/// paste dialog runs it again on Paste, as the paste mode or the settings may have changed while it was open.
#[must_use]
pub fn reasons(
    text: &str,
    kind: PasteKind,
    bracketed: bool,
    s: &PasteSettings,
) -> Vec<PasteReason> {
    let mut reasons = Vec::new();
    if s.confirm_line_breaks && !bracketed {
        let lines = line_count(text);
        if lines > 1 {
            reasons.push(PasteReason::Lines(lines));
        }
    }
    let limit = usize::try_from(s.confirm_over_kib).map_or(usize::MAX, |k| k.saturating_mul(1024));
    if s.confirm_over_kib > 0 && text.len() > limit {
        reasons.push(PasteReason::Large(text.len()));
    }
    if kind == PasteKind::Raw {
        let mut count = 0;
        let mut names = Vec::new();
        let mut more = false;
        for name in text.chars().filter_map(control_name) {
            count += 1;
            if !names.contains(&name) {
                if names.len() < MAX_NAMES {
                    names.push(name);
                } else {
                    more = true;
                }
            }
        }
        if count > 0 {
            reasons.push(PasteReason::Controls { count, names, more });
        }
    }
    reasons
}

/// One line of the dialog's question for `r`.
#[must_use]
pub fn reason_line(r: &PasteReason) -> String {
    match r {
        PasteReason::Lines(n) => format!(
            "{n} lines, and the program has not turned on bracketed paste: each line may run as a command."
        ),
        PasteReason::Large(bytes) => format!("{} KiB.", bytes.div_ceil(1024)),
        PasteReason::Controls { count, names, more } => {
            let mut list = names.join(", ");
            if *more {
                list.push_str(", …");
            }
            let noun = if *count == 1 {
                "character"
            } else {
                "characters"
            };
            format!("{count} control {noun} ({list}), sent as typed.")
        }
    }
}

/// `text` with C0 controls (but newline and tab) and DEL in caret notation
/// (`^@` to `^_`, `^?`): plain ASCII, which every font draws (egui's default
/// fonts lack the Control Pictures block).
pub(crate) fn visible_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\t' => out.push(c),
            '\u{0}'..='\u{1f}' | '\u{7f}' => {
                out.push('^');
                // XOR 0x40 maps 0x00..=0x1f to '@'..='_' and 0x7f to '?'.
                out.push(char::from(u8::try_from(c).unwrap_or(b'?') ^ 0x40));
            }
            _ => out.push(c),
        }
    }
    out
}

/// Appends the preview's closing line for `n` lines left.
fn more_lines(out: &mut String, n: usize) {
    let noun = if n == 1 { "line" } else { "lines" };
    let _ = write!(out, "… {n} more {noun}");
}

/// The dialog's preview of `text`: line breaks (`\n`, `\r`, `\r\n`) as breaks, tab kept, C0 and DEL in caret
/// notation, C1 as `<U+009B>`, cut at 200 lines or 16 KiB with a closing line saying how much is left (none when
/// only a final line break is left).
#[must_use]
pub fn preview(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(PREVIEW_BYTES + 64));
    let mut lines = 1;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let is_break = c == '\n' || c == '\r';
        if is_break && lines == PREVIEW_LINES {
            let skip = usize::from(c == '\r' && text[i + 1..].starts_with('\n'));
            let rest = &text[i + 1 + skip..];
            if !rest.is_empty() {
                out.push('\n');
                more_lines(&mut out, line_count(rest));
            }
            return out;
        }
        if i + c.len_utf8() > PREVIEW_BYTES {
            let rest = &text[i..];
            let at_line_start = text[..i].ends_with(['\n', '\r']);
            if at_line_start {
                more_lines(&mut out, line_count(rest));
            } else {
                let _ = write!(out, "\n… {} more KiB", rest.len().div_ceil(1024));
            }
            return out;
        }
        match c {
            '\r' => {
                if chars.peek().is_some_and(|&(_, n)| n == '\n') {
                    chars.next();
                }
                out.push('\n');
                lines += 1;
            }
            '\n' => {
                out.push('\n');
                lines += 1;
            }
            '\u{80}'..='\u{9f}' => {
                let _ = write!(out, "<U+{:04X}>", u32::from(c));
            }
            _ => {
                let mut buf = [0; 4];
                out.push_str(&visible_controls(c.encode_utf8(&mut buf)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
