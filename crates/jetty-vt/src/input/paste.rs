//! Pasted text: bracketing and sanitizing.

use crate::encode::{ESC, push_csi};
use crate::state::{DecMode, Modes};

/// The tail of both bracketed-paste markers after `ESC [`: `200~` starts a paste, `201~` ends it.
const MARKER_TAILS: [&[u8]; 2] = [b"200~", b"201~"];

/// Appends `text` as a program receives a paste.
///
/// With bracketed paste on the body sits between the two markers, even when empty. The body has the markers
/// removed, line breaks turned into CR, and every other control (C0, DEL, C1) turned into a space, so pasted text
/// can neither end the bracket early nor type a control. One left-to-right pass: a marker rebuilt by a removal
/// stays inert because every escape left over is a space.
pub(super) fn encode(modes: &Modes, text: &str, out: &mut Vec<u8>) {
    let bracketed = modes.dec(DecMode::BracketedPaste);
    out.reserve(text.len() + 12);
    if bracketed {
        push_csi(out);
        out.extend_from_slice(b"200~");
    }
    push_body(text.as_bytes(), out);
    if bracketed {
        push_csi(out);
        out.extend_from_slice(b"201~");
    }
}

/// U+009B, the C1 control for `ESC [`, in UTF-8.
const C1_CSI: [u8; 2] = [0xc2, 0x9b];

/// Appends `text` as Paste Raw sends it: every byte kept, controls and line breaks included, but never a marker.
///
/// Bracketed like [`encode`]. Exactly four byte forms are markers: `ESC [ 200 ~`, `ESC [ 201 ~`, and the same with
/// U+009B (UTF-8 `c2 9b`) in place of `ESC [`. The body is copied byte by byte; whenever what has been written ends
/// with a marker, those six bytes are dropped. A marker that a removal rebuilds is removed in turn, so one pass leaves
/// the body with none of the four, and text holding none comes out unchanged.
pub(super) fn encode_raw(modes: &Modes, text: &str, out: &mut Vec<u8>) {
    let bracketed = modes.dec(DecMode::BracketedPaste);
    out.reserve(text.len() + 12);
    if bracketed {
        push_csi(out);
        out.extend_from_slice(b"200~");
    }
    let start = out.len();
    for &byte in text.as_bytes() {
        out.push(byte);
        if byte == b'~' && out.len() - start >= 6 && ends_with_marker(&out[start..]) {
            out.truncate(out.len() - 6);
        }
    }
    if bracketed {
        push_csi(out);
        out.extend_from_slice(b"201~");
    }
}

/// Whether `body` ends with one of the four markers: `ESC [ 200 ~` or `ESC [ 201 ~`, or either with U+009B (UTF-8
/// `c2 9b`) for `ESC [`.
fn ends_with_marker(body: &[u8]) -> bool {
    body.len().checked_sub(6).is_some_and(|at| {
        let (prefix, tail) = body[at..].split_at(2);
        (prefix == [ESC, b'['] || prefix == C1_CSI) && MARKER_TAILS.contains(&tail)
    })
}

fn push_body(bytes: &[u8], out: &mut Vec<u8>) {
    let mut at = 0;
    while at < bytes.len() {
        let run = bytes[at..]
            .iter()
            .position(|&b| b < 0x20 || b == 0x7f || b == 0xc2)
            .unwrap_or(bytes.len() - at);
        out.extend_from_slice(&bytes[at..at + run]);
        at += run;
        let Some(&byte) = bytes.get(at) else { break };
        at += 1;
        match byte {
            ESC if starts_with_marker(&bytes[at..]) => at += 1 + MARKER_TAILS[0].len(),
            b'\r' => {
                out.push(b'\r');
                if bytes.get(at) == Some(&b'\n') {
                    at += 1;
                }
            }
            b'\n' => out.push(b'\r'),
            b'\t' => out.push(b'\t'),
            0xc2 => match bytes.get(at) {
                // C1 code points are the UTF-8 pairs C2 80 to C2 9F.
                Some(0x80..=0x9f) => {
                    out.push(b' ');
                    at += 1;
                }
                _ => out.push(0xc2),
            },
            _ => out.push(b' '),
        }
    }
}

/// Whether `rest`, the bytes after an `ESC`, begins `[200~` or `[201~`.
fn starts_with_marker(rest: &[u8]) -> bool {
    rest.strip_prefix(b"[")
        .is_some_and(|tail| MARKER_TAILS.iter().any(|marker| tail.starts_with(marker)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on() -> Modes {
        let mut modes = Modes::default();
        modes.set_dec(DecMode::BracketedPaste, true);
        modes
    }

    fn off() -> Modes {
        Modes::default()
    }

    fn p(modes: &Modes, text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        encode(modes, text, &mut out);
        out
    }

    fn raw(modes: &Modes, text: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        // Bytes that are not UTF-8 never reach the encoder; the tests use ASCII-only alphabets for those.
        encode_raw(
            modes,
            std::str::from_utf8(text).expect("test text is UTF-8"),
            &mut out,
        );
        out
    }

    #[test]
    fn raw_keeps_controls_and_line_breaks() {
        let text = "a\x1b[31mb\x03\n\r\n\u{9b}c";
        assert_eq!(raw(&off(), text.as_bytes()), text.as_bytes());
    }

    #[test]
    fn raw_is_bracketed_when_on() {
        assert_eq!(raw(&on(), b"x\x1b"), b"\x1b[200~x\x1b\x1b[201~");
        assert_eq!(raw(&on(), b""), b"\x1b[200~\x1b[201~");
    }

    #[test]
    fn raw_removes_markers_on_and_off() {
        let text = b"a\x1b[201~b\x1b[200~c";
        assert_eq!(raw(&on(), text), b"\x1b[200~abc\x1b[201~");
        assert_eq!(raw(&off(), text), b"abc");
    }

    #[test]
    fn raw_removal_never_rebuilds_a_marker() {
        let out = raw(&off(), b"\x1b[20\x1b[201~0~");
        assert!(!has_marker(&out), "{out:?}");
        let out = raw(&on(), b"\x1b[20\x1b[201~0~");
        assert!(!has_marker(&out[6..out.len() - 6]), "{out:?}");
    }

    fn has_marker(body: &[u8]) -> bool {
        body.windows(6).any(|w| MARKERS.contains(&w))
    }

    /// The four markers: the 7-bit forms and the C1 forms (U+009B is `c2 9b`).
    const MARKERS: [&[u8]; 4] = [b"\x1b[200~", b"\x1b[201~", b"\xc2\x9b200~", b"\xc2\x9b201~"];

    /// Deleting the markers until none is left: the oracle for the stack pass, valid because deletion is confluent.
    fn reference(text: &[u8]) -> Vec<u8> {
        let mut text = text.to_vec();
        while let Some(at) = text.windows(6).position(|w| MARKERS.contains(&w)) {
            text.drain(at..at + 6);
        }
        text
    }

    #[test]
    fn raw_removes_c1_markers() {
        let text = "a\u{9b}201~b\u{9b}200~c";
        assert_eq!(raw(&off(), text.as_bytes()), b"abc");
        assert_eq!(raw(&on(), text.as_bytes()), b"\x1b[200~abc\x1b[201~");
    }

    #[test]
    fn raw_removal_never_rebuilds_a_marker_across_forms() {
        for text in [
            "\u{9b}20\x1b[201~0~",
            "\x1b[20\u{9b}201~0~",
            "\u{9b}\u{9b}200~200~",
        ] {
            let out = raw(&off(), text.as_bytes());
            assert!(!has_marker(&out), "{text:?} -> {out:?}");
            assert_eq!(out, reference(text.as_bytes()));
        }
    }

    #[test]
    fn raw_body_never_holds_a_marker_exhaustive() {
        const ALPHABET: [u8; 7] = [0x1b, b'[', b'2', b'0', b'1', b'~', b'a'];
        let (on, off) = (on(), off());
        let mut text = Vec::new();
        let check = |text: &[u8]| {
            for (modes, bracketed) in [(&on, true), (&off, false)] {
                let out = raw(modes, text);
                let body = if bracketed {
                    assert!(out.starts_with(b"\x1b[200~") && out.ends_with(b"\x1b[201~"));
                    &out[6..out.len() - 6]
                } else {
                    &out[..]
                };
                assert!(!has_marker(body), "{text:?} -> {out:?}");
                if !has_marker(text) {
                    assert_eq!(body, text, "{text:?}");
                }
            }
        };
        // Every string of length 0..=8 (length 10 took 295 s in a debug build), counted in base 7.
        for len in 0..=8u32 {
            let total = ALPHABET.len().pow(len);
            for mut n in 0..total {
                text.clear();
                for _ in 0..len {
                    text.push(ALPHABET[n % ALPHABET.len()]);
                    n /= ALPHABET.len();
                }
                check(&text);
            }
        }
    }

    #[test]
    fn raw_body_never_holds_a_marker_seeded() {
        const TOKENS: [&[u8]; 12] = [
            b"\x1b[200~",
            b"\x1b[201~",
            b"\x1b[20",
            b"0~",
            b"1~",
            b"\x1b",
            b"[",
            b"a",
            "\u{9b}200~".as_bytes(),
            "\u{9b}201~".as_bytes(),
            "\u{9b}20".as_bytes(),
            "\u{9b}".as_bytes(),
        ];
        const ALPHABET: [u8; 7] = [0x1b, b'[', b'2', b'0', b'1', b'~', b'a'];
        // xorshift64 with a fixed seed: the same strings on every run.
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let (on, off) = (on(), off());
        let mut text = Vec::new();
        for _ in 0..200_000 {
            text.clear();
            let len = 12 + usize::try_from(next() % 29).expect("fits");
            while text.len() < len {
                let draw = usize::try_from(next() >> 33).expect("fits");
                if draw % 2 == 0 {
                    text.extend_from_slice(TOKENS[draw / 2 % TOKENS.len()]);
                } else {
                    text.push(ALPHABET[draw / 2 % ALPHABET.len()]);
                }
            }
            for (modes, bracketed) in [(&on, true), (&off, false)] {
                let out = raw(modes, &text);
                let body = if bracketed {
                    &out[6..out.len() - 6]
                } else {
                    &out[..]
                };
                assert!(!has_marker(body), "{text:?} -> {out:?}");
                assert_eq!(body, reference(&text), "{text:?}");
            }
        }
    }

    #[test]
    fn bracketed_paste_wraps_the_text() {
        assert_eq!(p(&on(), "ls -l"), b"\x1b[200~ls -l\x1b[201~");
        assert_eq!(p(&on(), ""), b"\x1b[200~\x1b[201~");
    }

    #[test]
    fn unbracketed_paste_is_bare() {
        assert_eq!(p(&off(), "ls -l"), b"ls -l");
        assert_eq!(p(&off(), ""), b"");
    }

    #[test]
    fn newlines_become_carriage_returns() {
        assert_eq!(p(&off(), "a\nb\r\nc\rd\n"), b"a\rb\rc\rd\r");
        assert_eq!(p(&off(), "\r\n\r\n"), b"\r\r");
    }

    #[test]
    fn tab_and_text_are_kept() {
        let text = "a\tb h\u{e9}llo \u{4e2d} \u{1f600}";
        assert_eq!(p(&off(), text), text.as_bytes());
    }

    #[test]
    fn controls_become_spaces() {
        assert_eq!(
            p(&off(), "a\x00b\x03c\x1bd\x7fe\u{9b}f\u{85}g"),
            b"a b c d e f g"
        );
    }

    #[test]
    fn paste_markers_are_removed() {
        let text = "a\x1b[201~rm -rf ~\x1b[200~b";
        assert_eq!(p(&on(), text), b"\x1b[200~arm -rf ~b\x1b[201~");
        assert_eq!(p(&off(), text), b"arm -rf ~b");
    }

    #[test]
    fn a_marker_rebuilt_by_removal_is_inert() {
        assert_eq!(
            p(&on(), "\x1b[20\x1b[201~1~x"),
            b"\x1b[200~ [201~x\x1b[201~"
        );
    }

    #[test]
    fn eight_bit_csi_is_not_a_marker() {
        assert_eq!(p(&off(), "a\u{9b}201~b"), b"a 201~b");
    }

    #[test]
    fn a_marker_cut_short_is_sanitized() {
        assert_eq!(p(&off(), "x\x1b[201"), b"x [201");
        assert_eq!(p(&off(), "\x1b"), b" ");
    }

    #[test]
    fn a_megabyte_paste_is_linear_and_exact() {
        const REPS: usize = 349_526;
        let mut text = String::new();
        let mut expected = b"\x1b[200~".to_vec();
        for rep in 0..REPS {
            if rep % 1_000 == 0 {
                text.push_str("\x1b[201~");
            }
            text.push_str("ab\n");
            expected.extend_from_slice(b"ab\r");
        }
        expected.extend_from_slice(b"\x1b[201~");
        let out = p(&on(), &text);
        assert_eq!(out.len(), 6 + 3 * REPS + 6);
        assert!(out == expected);
    }
}
