//! Making terminal text safe to show in a notification.

use super::{MAX_MESSAGE, MAX_SUMMARY, MAX_WORKSPACE};

/// Bidi controls (U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069) and zero-width characters (U+200B to
/// U+200D, U+2060, U+FEFF): invisible, and able to make text read as something else.
fn is_spoofing(c: char) -> bool {
    matches!(
        c,
        '\u{61c}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

/// Makes `s` safe to show: control and spoofing characters dropped (line breaks and tabs become spaces), whitespace
/// trimmed from both ends, at most `max` characters with `…` marking a cut. Leading whitespace does not count toward
/// `max`; a cut happens only when more than whitespace lies past `max`, and never leaves whitespace before the `…`.
pub(crate) fn clean(s: &str, max: usize) -> String {
    let mut rest = s
        .chars()
        .map(|c| {
            if matches!(c, '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .filter(|&c| !c.is_control() && !is_spoofing(c))
        .skip_while(|c| c.is_whitespace());
    let mut out: String = rest.by_ref().take(max).collect();
    let cut = rest.any(|c| !c.is_whitespace());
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

/// The summary and body of a notification. The summary is `title` as plain text; the body is `label`, the message
/// when there is one, then the workspace name `ws`, one per line (an empty `label` is left out). Terminal output
/// may be hostile: control characters are stripped and lengths capped, and `&`, `<` and `>` in the body are
/// escaped only when `markup` says the service renders it.
pub fn notification_text(
    title: &str,
    label: &str,
    msg: Option<&str>,
    ws: &str,
    markup: bool,
) -> (String, String) {
    let mut summary = clean(title, MAX_SUMMARY);
    if summary.is_empty() {
        "Jetty".clone_into(&mut summary);
    }
    let mut lines = Vec::new();
    if !label.is_empty() {
        lines.push(label.to_owned());
    }
    if let Some(m) = msg.map(|m| clean(m, MAX_MESSAGE)).filter(|m| !m.is_empty()) {
        lines.push(m);
    }
    lines.push(clean(ws, MAX_WORKSPACE));
    let body = lines.join("\n");
    (summary, if markup { escape(&body) } else { body })
}
