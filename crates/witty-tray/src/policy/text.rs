//! Making terminal text safe to show in a notification.

use super::{MAX_MESSAGE, MAX_SUMMARY, MAX_WORKSPACE};

/// Bidi controls and characters that can hide in a label, including the soft hyphen, combining grapheme joiner,
/// invisible operators and Hangul filler. Keep variation selectors for emoji. See [`is_joiner`] for ZWNJ and ZWJ.
fn is_spoofing(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{200b}'
            | '\u{200e}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{3164}'
            | '\u{feff}'
    )
}

/// The zero-width non-joiner and joiner: invisible, but Persian and Indic words and emoji sequences need them.
fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// Whether a joiner may stand beside `c`: not beside ASCII, where it could only hide, nor beside a space, which
/// joins nothing.
fn joins(c: char) -> bool {
    !c.is_ascii() && !c.is_whitespace()
}

/// Makes `s` safe to show: control and spoofing characters dropped (line breaks and tabs become spaces), whitespace
/// trimmed from both ends, at most `max` characters with `…` marking a cut. Leading whitespace does not count toward
/// `max`; a cut happens only when more than whitespace lies past `max`, and never leaves whitespace before the `…`.
///
/// A joiner ([`is_joiner`]) stays only between two shown characters that are neither ASCII nor whitespace, so it
/// cannot hide in a plain-ASCII title; of several in a row the first stays. It counts toward `max`, and a cut never
/// leaves one before the `…`.
pub(crate) fn clean(s: &str, max: usize) -> String {
    let chars = s
        .chars()
        .map(|c| {
            if matches!(c, '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .filter(|&c| !c.is_control() && !is_spoofing(c));
    let mut out = String::new();
    let mut shown = 0;
    let mut cut = false;
    // A joiner after a character it may stand beside, waiting for the next one.
    let mut held = None;
    for c in chars {
        if is_joiner(c) {
            if held.is_none() && out.chars().next_back().is_some_and(joins) {
                held = Some(c);
            }
            continue;
        }
        let joiner = held.take().filter(|_| joins(c));
        if c.is_whitespace() && (shown == 0 || shown >= max) {
            continue;
        }
        let room = max - shown;
        let needs = 1 + usize::from(joiner.is_some());
        if needs > room {
            cut = true;
            break;
        }
        out.extend(joiner);
        out.push(c);
        shown += needs;
    }
    out.truncate(out.trim_end().len());
    if cut {
        out.push('…');
    }
    out
}

pub(crate) fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Returns the plain summary, the body and the plain workspace name. The body lists the status label,
/// message and workspace on separate lines, omitting empty labels and messages. Terminal output may be
/// hostile, so strip controls and cap lengths. Only the body needs escaping when the service renders markup.
pub fn notification_text(
    title: &str,
    label: &str,
    msg: Option<&str>,
    ws: &str,
    markup: bool,
) -> (String, String, String) {
    let mut summary = clean(title, MAX_SUMMARY);
    if summary.is_empty() {
        "Witty".clone_into(&mut summary);
    }
    let workspace = clean(ws, MAX_WORKSPACE);
    let message = msg.map_or_default(|m| clean(m, MAX_MESSAGE));
    let mut lines = Vec::new();
    if !label.is_empty() {
        lines.push(label);
    }
    if !message.is_empty() {
        lines.push(&message);
    }
    lines.push(&workspace);
    let body = lines.join("\n");
    (
        summary,
        if markup { escape(&body) } else { body },
        workspace,
    )
}
