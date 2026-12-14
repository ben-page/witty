//! A handoff from an older build: the bytes an older build's state writer wrote for a fixed input, checked in, must
//! restore in this build as this build reads the input itself.

use super::*;

/// The pinned case's input, fed to a terminal built from [`small`]: what the state writer writes for it is pinned.
/// It never changes: a new case gets a new name and its own pins. Twelve numbered lines (a full history); colors and
/// a link; a wide character wrapping into a leading spacer; a tab start; a shell prompt, its input, its output and its
/// command end, with a folder; text on the alternate screen, left again; `?1048` set; a title and a pushed title;
/// then `ESC [ 1 ?`, which leaves the parser ignoring the rest of the CSI.
const HEAD: &str = concat!(
    "line 1\r\nline 2\r\nline 3\r\nline 4\r\nline 5\r\nline 6\r\n",
    "line 7\r\nline 8\r\nline 9\r\nline 10\r\nline 11\r\nline 12\r\n",
    "\x1b[31;44mred\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\\x1b[m\r\n",
    "abcdefghi中\r\n",
    "a\tb\r\n",
    "\x1b]7;file://host/a\x1b\\\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\ls\x1b]133;C\x1b\\\r\n",
    "out\r\n\x1b]133;D;1\x1b\\",
    "\x1b[?1049h\x1b[44m\x1b[2J\x1b[1;1Hfull screen\x1b[?1049l",
    "\x1b[?1048h",
    "\x1b]2;first\x1b\\\x1b[22t\x1b]2;second\x1b\\",
    "\x1b[1?",
);

/// What is fed after [`HEAD`]: it finishes the CSI the parser is ignoring.
const REST: &[u8] = b"5mX";

/// What a pin that no longer restores means.
const NO_LONGER_RESTORES: &str = "an older build's handoff no longer restores: changing how the engine parses a \
    sequence the state writer writes is a handoff compatibility change (docs/engineering/jetty-vt.md § The state \
    writer)";

/// The pins of [`HEAD`]'s written state, oldest first: `(the day a build wrote it, its bytes escaped)`. A build whose
/// writer writes different bytes adds a pin named for its day and keeps the older ones.
const PINNED: &[(&str, &str)] = &[(
    "2026-12-14",
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/testdata/state-vt/2026-12-14.txt"
    )),
)];

/// Reverses `<[u8]>::escape_ascii`: `\t`, `\r`, `\n`, `\\`, `\'`, `\"` and `\xHH`; any other character stands for
/// itself. A raw newline or carriage return is ignored, so a pin may be wrapped anywhere, in LF or CRLF. Panics on
/// text `escape_ascii` does not write.
fn unescape(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chars = text.chars().filter(|&c| c != '\n' && c != '\r');
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(u8::try_from(c).expect("escaped text is ASCII"));
            continue;
        }
        let byte = match chars.next() {
            Some('t') => b'\t',
            Some('r') => b'\r',
            Some('n') => b'\n',
            Some('\\') => b'\\',
            Some('\'') => b'\'',
            Some('"') => b'"',
            Some('x') => {
                let hex: String = chars.by_ref().take(2).collect();
                u8::from_str_radix(&hex, 16).expect("two hex digits follow \\x")
            }
            other => panic!("no escape \\{other:?}"),
        };
        out.push(byte);
    }
    out
}

#[test]
fn unescape_inverts_escape_ascii() {
    let bytes: Vec<u8> = (0..=u8::MAX).collect();
    let escaped = bytes.escape_ascii().to_string();
    let mut wrapped = String::new();
    for (i, c) in escaped.chars().enumerate() {
        wrapped.push(c);
        if i % 7 == 6 {
            wrapped.push('\n');
        }
    }
    assert_eq!(unescape(&wrapped), bytes);
    // A checkout that turns line ends into CRLF (`core.autocrlf`) wraps it in CRLF.
    assert_eq!(unescape(&wrapped.replace('\n', "\r\n")), bytes);
    // An escaped backslash, then `x41`: not the byte `A`.
    assert_eq!(unescape(r"\\x41"), br"\x41");
}

/// `bytes` escaped as a pin holds them, wrapped after each `\r\n` escape.
fn pin_text(bytes: &[u8]) -> String {
    bytes
        .escape_ascii()
        .to_string()
        .replace(r"\r\n", "\\r\\n\n")
}

/// Whether `haystack` holds `needle`.
fn holds(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[test]
fn every_pin_restores_as_this_build_reads_its_input() {
    use super::super::observe::assert_observe_the_same_noting;
    let config = small();
    for (date, pin) in PINNED {
        let pin = unescape(pin);
        // The sequences whose parsing the writer relies on: a prompt mark with no fresh line, a switch that clears
        // nothing, a mode that saves the cursor, and a sequence that reaches the CSI ignore state.
        for sequence in [&b"\x1b]133;P"[..], b"\x1b[?47h", b"\x1b[?1048h", b"\x1b[0?"] {
            assert!(
                holds(&pin, sequence),
                "the pin of {date} does not hold {}",
                sequence.escape_ascii()
            );
        }
        let mut source = terminal(&config, HEAD.as_bytes());
        let mut target = terminal(&config, &pin);
        let note = format!("the pin of {date}: {NO_LONGER_RESTORES}");
        assert_observe_the_same_noting(&source, &target, HEAD.as_bytes(), &pin, &note);
        for t in [&mut source, &mut target] {
            t.feed(REST, std::time::Instant::now(), &mut crate::event::Discard);
        }
        let input = [HEAD.as_bytes(), REST].concat();
        let written = [&pin[..], REST].concat();
        assert_observe_the_same_noting(&source, &target, &input, &written, &note);
    }
}

#[test]
fn the_newest_pin_is_what_this_build_writes() {
    let written = terminal(&small(), HEAD.as_bytes()).state_as_vt();
    let newest = PINNED.last().map(|(_, pin)| unescape(pin));
    assert!(
        newest.as_deref() == Some(&written[..]),
        "this build writes the pinned case's state differently from the newest pin: add a pin named for today \
         (crates/jetty-vt/testdata/state-vt/<YYYY-MM-DD>.txt, listed last in PINNED) holding the escaped bytes \
         below, and keep the older pins, which every later build must still restore\n{}",
        pin_text(&written)
    );
}

#[test]
fn the_osc_cap_is_pinned() {
    assert_eq!(
        crate::parser::MAX_OSC_BYTES,
        1 << 20,
        "an older build cut an OSC at its own cap and wrote the kept bytes plus one, so a different cap restores the \
         cut differently: changing it is a handoff compatibility change"
    );
}
