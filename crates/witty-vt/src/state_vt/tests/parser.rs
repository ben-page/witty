//! A sequence a round trip leaves unfinished finishes the same in the target.

use super::*;

/// Feeds `head` to a terminal, round trips it into a fresh one, then feeds `rest` to both and asserts they observe the
/// same: the sequence `head` leaves unfinished finishes in the target as in the source.
#[track_caller]
fn assert_finishes_the_same(config: &Config, head: &[u8], rest: &[u8]) {
    use super::super::observe::{assert_observe_the_same, assert_terminal_round_trips};
    let mut source = terminal(config, head);
    let written = [&source.state_as_vt()[..], rest].concat();
    let mut target = assert_terminal_round_trips(&source, head);
    for t in [&mut source, &mut target] {
        t.feed(rest, std::time::Instant::now(), &mut crate::event::Discard);
    }
    assert_observe_the_same(&source, &target, &[head, rest].concat(), &written);
}

#[test]
fn an_unfinished_sequence_finishes_the_same() {
    let config = small();
    let cases: [(&[u8], &[u8]); 9] = [
        (b"\x1b[", b"31mX"),
        (b"\x1b[1;", b"4H"),
        (b"\x1b[?", b"25l"),
        (b"\x1b[>4;", b"2m"),
        (b"\x1b(", b"0q"),
        (b"\x1b]2;par", b"tial\x07"),
        (b"\x1bP=1s", b"\x1b\\"),
        (b"\xe4\xb8", b"\xad"),
        (b"\x1b[38:2::1:2", b":3mX"),
    ];
    for (head, rest) in cases {
        assert_finishes_the_same(&config, head, rest);
    }
}

/// Every state the parser can rest in, the ignore and string states included.
#[test]
fn every_parser_state_finishes_the_same() {
    let config = small();
    // The 32 parameters the parser keeps.
    let full = "1;".repeat(32);
    let cases: Vec<(Vec<u8>, &[u8])> = vec![
        // Ground: nothing pending, a cut character after text and a pen, one begun after an abandoned ESC.
        (b"abc".to_vec(), b"def"),
        (b"\x1b[31mab\xf0\x9f".to_vec(), b"\x98\x80X"),
        (b"\xc3".to_vec(), b"\xa9"),
        (b"\xe4".to_vec(), b"AB"),
        (b"\x1b\xe4\xb8".to_vec(), b"\xadX"),
        // Escape, and its intermediates: one, two, and a third that makes the final dispatch nothing.
        (b"\x1b".to_vec(), b"7"),
        (b"\x1b(((".to_vec(), b"0q"),
        (b"\x1b#".to_vec(), b"8"),
        // A CSI header: entry, parameters (dropped past the cap, saturated), intermediates, ignored.
        (b"ab\x1b[".to_vec(), b"2D!"),
        (format!("\x1b[{full}4").into_bytes(), b"mX"),
        (format!("\x1b[{full}").into_bytes(), b"mX"),
        (b"\x1b[2;99999".to_vec(), b"HX"),
        (b"\x1b[2 ".to_vec(), b"qX"),
        (b"\x1b[2   ".to_vec(), b"qX"),
        (b"\x1b[!".to_vec(), b"pX"),
        (b"\x1b[1?".to_vec(), b"5mX"),
        // A DCS header: entry, parameters, intermediates; hooked, its data, an ESC in it; ignored.
        (b"\x1bP".to_vec(), b"=1s\x1b\\"),
        (b"\x1bP=".to_vec(), b"1s\x1b\\"),
        (b"\x1bP=1 ".to_vec(), b"s\x1b\\X"),
        (b"\x1bP=1   ".to_vec(), b"s\x1b\\X"),
        (b"\x1bP=1sdata".to_vec(), b"more\x1b\\X"),
        (b"\x1b[?2026h\x1bP=2s".to_vec(), b"\x1b\\X"),
        (b"\x1bPq#0".to_vec(), b"data\x1b\\X"),
        (b"\x1bP=1sdata\x1b".to_vec(), b"\\X"),
        (b"\x1bP=1s\x1b".to_vec(), b"[31mX"),
        (b"\x1bP=1?".to_vec(), b"s\x1b\\X"),
        // OSC: being read, an ESC in it, and cut at the cap (only a title survives the cut).
        (b"\x1b]2;title\x1b".to_vec(), b"\\X"),
        (b"\x1b]2;title\x1b".to_vec(), b"[31mX"),
        (b"\x1b]7;file://host/".to_vec(), b"tmp\x1b\\"),
        // SOS, PM and APC.
        (b"\x1bX".to_vec(), b"a\x1b\\X"),
        (b"\x1b^ab".to_vec(), b"c\x1b\\X"),
        (b"\x1b_abc".to_vec(), b"def\x07ghi\x1b\\X"),
    ];
    for (head, rest) in cases {
        assert_finishes_the_same(&config, &head, rest);
    }
}

#[test]
fn an_osc_cut_at_the_cap_finishes_the_same() {
    // Its kept bytes are written, and one more, so the target's is cut too: a cut shell mark is dropped (whole, it
    // marks the row), a cut title kept.
    let config = small();
    for head in [&b"\x1b]133;A;k="[..], b"\x1b]2;"] {
        let mut head = head.to_vec();
        head.resize(2 + crate::parser::MAX_OSC_BYTES + 10, b'a');
        assert_finishes_the_same(&config, &head, b"\x1b\\X");
    }
}
