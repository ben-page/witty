//! OSC 52 requests are not clipboard access or replies.
use super::{feed, term, writes};
use crate::TermEvent;
use base64::{Engine as _, engine::general_purpose::STANDARD};

#[test]
fn osc52_utf8_clear_rejects_nontext_and_does_not_reply() {
    let mut t = term();
    for s in ["?", "!!", "/w==", "AA==", "aGk==", "aGk=x", "===="] {
        assert_eq!(feed(&mut t, &format!("\x1b]52;c;{s}\x07")), [], "{s}");
    }
    assert_eq!(writes(&mut t, "\x1b]52;c;?\x07\x1b[5n"), b"\x1b[0n");
    for s in ["aGk=", "aGk"] {
        assert_eq!(
            feed(&mut t, &format!("\x1b]52;c;{s}\x07")),
            [TermEvent::ClipboardWrite("hi".into())]
        );
    }
    assert_eq!(
        feed(&mut t, "\x1b]52;c;\x07"),
        [TermEvent::ClipboardWrite(String::new())]
    );
}

#[test]
fn osc52_caps_decoded_bytes_and_keeps_one_complete_request() {
    let mut t = term();
    let max = witty_protocol::MAX_CLIPBOARD_BYTES;
    let input = |len| format!("\x1b]52;c;{}\x07", STANDARD.encode(vec![b'x'; len]));
    assert!(
        matches!(feed(&mut t, &input(max)).as_slice(), [TermEvent::ClipboardWrite(s)] if s.len()==max)
    );
    assert_eq!(feed(&mut t, &input(max + 1)), []);
    assert_eq!(feed(&mut t, &input(max + 4)), []);
    assert_eq!(
        feed(&mut t, &"\x1b]52;c;YQ==\x07".repeat(1000)),
        [TermEvent::ClipboardWrite("a".into())]
    );
}

#[test]
fn osc52_a_control_in_an_otherwise_empty_payload_is_not_a_clear() {
    assert_eq!(feed(&mut term(), "\x1b]52;c;\x01\x07"), []);
}
