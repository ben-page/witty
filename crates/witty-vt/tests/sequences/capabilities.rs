//! Device control strings that query terminal settings and capabilities.
use crate::support::{feed, reply, terminal, terminal_with};
use witty_vt::{Config, ReplyKind, ReplyKinds, Size};

#[test]
fn decrqss_reports_only_settings_the_terminal_tracks() {
    let mut t = terminal(18, 6);
    feed(
        &mut t,
        b"\x1b[2;5r\x1b[6 q\x1b[>4;2m\x1b[1;4:3;31;58;2;11;22;33m",
    );
    for (setting, value) in [
        ("m", "0;1;4:3;31;58;2;11;22;33m"),
        (" q", "6 q"),
        ("r", "2;5r"),
        ("s", "1;18s"),
        (">4m", ">4;2m"),
        ("*|", "6*|"),
    ] {
        let query = format!("\x1bP$q{setting}\x1b\\");
        assert_eq!(
            feed(&mut t, query.as_bytes()),
            [reply(&format!("\x1bP1$r{value}\x1b\\"))]
        );
    }
    for unknown in [
        "", "\"q", "\"p", "t", "$|", "*x", ">2m", ">4f", ">4t", "x", " qz",
    ] {
        let query = format!("\x1bP$q{unknown}\x1b\\");
        assert_eq!(feed(&mut t, query.as_bytes()), [reply("\x1bP0$r\x1b\\")]);
    }
}

#[test]
fn decrqss_keeps_query_order_and_obeys_reply_policy() {
    let mut t = terminal(10, 2);
    let queries = b"\x1b[5n\x1bP$qm\x1b\\\x1bP$q q\x1b\\\x1b[6n";
    assert_eq!(
        feed(&mut t, queries),
        [
            reply("\x1b[0n"),
            reply("\x1bP1$r0m\x1b\\"),
            reply("\x1bP1$r0 q\x1b\\"),
            reply("\x1b[1;1R"),
        ]
    );
    let mut config = Config::new(Size::new(10, 2));
    config.replies = ReplyKinds::V1_DEFAULT.without(ReplyKind::ModeReport);
    assert_eq!(
        feed(&mut terminal_with(config), queries),
        [reply("\x1b[0n"), reply("\x1b[1;1R")]
    );
}

#[test]
fn decrqss_only_replies_on_st_and_keeps_partial_data_at_handoff() {
    let bytes = b"\x1bP$q q\x1b\\";
    for split in 0..bytes.len() {
        let mut source = terminal(10, 2);
        feed(&mut source, b"\x1b[5 q");
        assert_eq!(feed(&mut source, &bytes[..split]), []);
        let mut target = terminal(10, 2);
        assert_eq!(feed(&mut target, &source.state_as_vt()), []);
        assert_eq!(
            feed(&mut target, &bytes[split..]),
            [reply("\x1bP1$r5 q\x1b\\")],
            "split {split}"
        );
    }
    let mut t = terminal(10, 2);
    assert_eq!(
        feed(&mut t, b"\x1bP$qm\x18\x1bP$qm\x1a\x1bP$qm\x1b[5n"),
        [reply("\x1b[0n")]
    );
    assert_eq!(feed(&mut t, b"\x1bP1$qm\x1b\\\x1bP?$qm\x1b\\"), []);
}

fn with_capabilities() -> witty_vt::Terminal {
    let mut config = Config::new(Size::new(10, 2));
    config.replies = ReplyKinds::V1_DEFAULT.with(ReplyKind::Capabilities);
    terminal_with(config)
}

#[test]
fn xtgettcap_reports_term_and_colors_in_one_reply_only_when_enabled() {
    let query = b"\x1bP+q544e;436F;524742\x1b\\";
    assert_eq!(feed(&mut terminal(10, 2), query), []);
    let mut t = with_capabilities();
    assert_eq!(
        feed(&mut t, query),
        [reply(
            "\x1bP1+r544e=787465726D2D323536636F6C6F72;436F=323536;524742=38\x1b\\"
        )]
    );
    assert_eq!(
        feed(&mut t, b"\x1bP+q6e616d65;636f6c6f7273\x1b\\"),
        [reply(
            "\x1bP1+r6e616d65=787465726D2D323536636F6C6F72;636f6c6f7273=323536\x1b\\"
        )]
    );
}

#[test]
fn xtgettcap_uses_live_input_modes_and_preserves_order_at_handoff() {
    let mut t = with_capabilities();
    assert_eq!(
        feed(&mut t, b"\x1bP+q6b75\x1b\\\x1b[?1h\x1bP+q6B63757531\x1b"),
        [reply("\x1bP1+r6b75=1B5B41\x1b\\")]
    );
    let mut target = with_capabilities();
    assert_eq!(feed(&mut target, &t.state_as_vt()), []);
    assert_eq!(
        feed(&mut target, b"\\\x1b[5n\x1bP+q6B6631\x1b\\"),
        [
            reply("\x1bP1+r6B63757531=1B4F41\x1b\\"),
            reply("\x1b[0n"),
            reply("\x1bP1+r6B6631=1B4F50\x1b\\")
        ]
    );
}

#[test]
fn xtgettcap_stops_at_an_unknown_name_and_rejects_malformed_requests() {
    let mut t = with_capabilities();
    assert_eq!(
        feed(&mut t, b"\x1bP+q7A7A;436F\x1b\\"),
        [reply("\x1bP0+r7A7A\x1b\\")]
    );
    assert_eq!(
        feed(&mut t, b"\x1bP+q436F;7A7A;544e\x1b\\"),
        [reply("\x1bP1+r436F=323536;7A7A\x1b\\")]
    );
    let many = vec!["436F"; 33].join(";");
    let huge = "41".repeat(300);
    for invalid in [
        "",
        "x",
        "0",
        "0g",
        "436F;",
        "436F;;544e",
        "43\n6F",
        "436F;0g",
        &many,
        &huge,
    ] {
        let query = format!("\x1bP+q{invalid}\x1b\\");
        assert_eq!(
            feed(&mut t, query.as_bytes()),
            [reply("\x1bP0+r\x1b\\")],
            "{invalid:?}"
        );
    }
    assert_eq!(
        feed(&mut t, b"\x1bP+q436F\x18\x1bP+q436F\x1a\x1bP+q436F\x1b[5n"),
        [reply("\x1b[0n")]
    );
}
