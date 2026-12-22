//! Replies the engine writes back (and the queries that get none).

use super::{feed, term, writes};
use crate::TermState;
use crate::ports::EmulatorSettings;

#[test]
fn da_query_produces_a_reply_and_no_event() {
    let mut t = term();
    assert!(writes(&mut t, "\x1b[c").starts_with(b"\x1b[?"));
    assert_eq!(feed(&mut t, "\x1b[c"), []);
}

#[test]
fn kitty_keyboard_query_gets_no_reply() {
    // `TermState::new` builds a terminal without the kitty keyboard protocol, so `CSI ? u` gets no reply.
    let mut t = term();
    assert_eq!(writes(&mut t, "\x1b[?u"), b"");
}

#[test]
fn da1_reply_is_wittys_identity() {
    let mut t = term();
    assert_eq!(writes(&mut t, "\x1b[c"), b"\x1b[?62;4;22c");
    assert_eq!(writes(&mut t, "\x1b[0c"), b"\x1b[?62;4;22c");
}

#[test]
fn allowed_replies_follow_the_reply_policy() {
    // Every reply kind the policy allows, with exact bytes.
    let mut t = term();
    let mut one = |q: &str, want: &[u8]| {
        assert_eq!(writes(&mut t, q), want, "{q:?}");
    };
    // Ruled by corpus case da2_reports_kind_version_and_zero.
    one("\x1b[>c", b"\x1b[>1;0;0c");
    one("\x1b[5n", b"\x1b[0n");
    one("ab\r\ncd\x1b[6n", b"\x1b[2;3R");
    one("\x1b[?2004h\x1b[?2004$p", b"\x1b[?2004;1$y");
    one("\x1b[4$p", b"\x1b[4;2$y");
    one("\x1b[18t", b"\x1b[8;5;20t");
}

#[test]
fn xtsmgraphics_reports_color_registers_even_without_cell_metrics() {
    assert_eq!(writes(&mut term(), "\x1b[?1;1;0S"), b"\x1b[?1;0;256S");
}

#[test]
fn xtgettcap_reports_the_childs_terminal_and_color_support() {
    assert_eq!(
        writes(&mut term(), "\x1bP+q544e;436F;524742\x1b\\"),
        b"\x1bP1+r544e=787465726D2D323536636F6C6F72;436F=323536;524742=38\x1b\\"
    );
}

#[test]
fn pixel_reports_follow_the_measured_grid_across_resize() {
    let mut t = term();
    let query = "\x1b[16t\x1b[14t";
    assert_eq!(writes(&mut t, query), b"");
    t.set_cell_pixels(10, 20);
    assert_eq!(writes(&mut t, query), b"\x1b[6;20;10t\x1b[4;100;200t");
    t.resize(80, 24);
    assert_eq!(t.text_pixels(), Some((800, 480)));
    assert_eq!(writes(&mut t, query), b"\x1b[6;20;10t\x1b[4;480;800t");
}

#[test]
fn kitty_graphics_query_is_answered_without_placement() {
    assert_eq!(
        writes(&mut term(), "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\"),
        b"\x1b_Gi=31;OK\x1b\\"
    );
}

#[test]
fn xtversion_reports_witty_before_the_extended_cursor_position() {
    let answer = concat!(
        "\x1bP>|Witty(",
        env!("CARGO_PKG_VERSION"),
        ")\x1b\\\x1b[?1;1;1R"
    );
    assert_eq!(writes(&mut term(), "\x1b[>q\x1b[?6n"), answer.as_bytes());
}

#[test]
fn kitty_flags_are_not_tracked_with_the_protocol_off() {
    // The protocol is off for `TermState::new`: a program's push is not tracked, and the
    // flags query is not answered.
    assert_eq!(writes(&mut term(), "\x1b[>1u\x1b[?u"), b"");
}

#[test]
fn kitty_on_answers_the_flags_query_before_da1() {
    let mut t = TermState::with_kitty_keyboard(20, 5, 1000, true);
    // A fresh terminal's flags are 0; the server end-to-end test sees `?1u` because the child pushed 1 first.
    assert_eq!(writes(&mut t, "\x1b[?u\x1b[c"), b"\x1b[?0u\x1b[?62;4;22c");
}

#[test]
fn kitty_off_answers_only_da1() {
    let da1 = b"\x1b[?62;4;22c";
    let mut off = TermState::with_kitty_keyboard(20, 5, 1000, false);
    assert_eq!(writes(&mut off, "\x1b[?u\x1b[c"), da1);
    assert_eq!(writes(&mut term(), "\x1b[?u\x1b[c"), da1);
}

#[test]
fn graphics_and_other_replies_preserve_input_order_at_every_split() {
    let input = concat!(
        "\x1b[5n\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\",
        "\x1bP$qm\x1b\\\x1b[?996n\x1b[>q\x1b[?6n"
    );
    let expected = concat!(
        "\x1b[0n\x1b_Gi=31;OK\x1b\\\x1bP1$r0m\x1b\\\x1b[?997;1n",
        "\x1bP>|Witty(",
        env!("CARGO_PKG_VERSION"),
        ")\x1b\\\x1b[?1;1;1R"
    );
    for split in 0..=input.len() {
        let mut t = term();
        let mut reply = writes(&mut t, &input[..split]);
        reply.extend(writes(&mut t, &input[split..]));
        assert_eq!(reply, expected.as_bytes(), "split at {split}");
    }
}

/// The old server may have resized the terminal and stopped before it sent the report.
#[test]
fn a_restored_subscriber_is_owed_one_size_report() {
    let restored = |bytes: &[u8]| {
        TermState::from_vt(
            20,
            5,
            EmulatorSettings {
                scrollback: 50,
                kitty_keyboard: false,
                ..EmulatorSettings::default()
            },
            bytes,
            std::time::Instant::now(),
        )
    };
    let mut old = term();
    writes(&mut old, "\x1b[?2048h");
    let mut new = restored(&old.state_as_vt());
    assert_eq!(new.take_size_report(), Some(b"\x1b[48;5;20;0;0t".to_vec()));
    assert_eq!(new.take_size_report(), None);
    assert_eq!(restored(&term().state_as_vt()).take_size_report(), None);
}
