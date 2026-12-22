use crate::support::{feed, reply, terminal};
use witty_vt::{DecMode, TerminalColors};

fn base() -> TerminalColors {
    TerminalColors {
        foreground: [1, 2, 3],
        background: [4, 5, 6],
        cursor: [7, 8, 9],
        selection: [0; 3],
        palette: [[9, 10, 11]; 16],
        light: true,
    }
}

#[test]
fn theme_and_reverse_video_report_without_modifying_written_styles() {
    let mut t = terminal(3, 1);
    assert_eq!(t.set_colors(base()), None);
    assert_eq!(feed(&mut t, b"\x1b[?996n"), [reply("\x1b[?997;2n")]);
    feed(&mut t, b"A\x1b[?5h");
    assert!(t.modes().dec(DecMode::ReverseVideo));
    assert_eq!(feed(&mut t, b"\x1b[?5$p"), [reply("\x1b[?5;1$y")]);
    feed(&mut t, b"\x1b[?5l");
    assert!(!t.modes().dec(DecMode::ReverseVideo));
}

#[test]
fn palette_pairs_queries_resets_and_both_terminators() {
    let mut t = terminal(3, 1);
    t.set_colors(base());
    assert_eq!(
        feed(&mut t, b"\x1b]4;2;#aa00cc;2;?;17;rgb:f/0/e;17;?\x07"),
        [
            reply("\x1b]4;2;rgb:aaaa/0000/cccc\x07"),
            reply("\x1b]4;17;rgb:ffff/0000/eeee\x07")
        ]
    );
    assert_eq!(
        feed(&mut t, b"\x1b]104;2\x07\x1b]4;2;?;17;?\x1b\\"),
        [
            reply("\x1b]4;2;rgb:0909/0a0a/0b0b\x1b\\"),
            reply("\x1b]4;17;rgb:ffff/0000/eeee\x1b\\")
        ]
    );
    assert_eq!(
        feed(&mut t, b"\x1b]104\x07\x1b]4;17;?\x07"),
        [reply("\x1b]4;17;rgb:0000/0000/5f5f\x07")]
    );
}

#[test]
fn dynamic_colors_are_local_and_ris_restores_the_latest_host() {
    let mut t = terminal(3, 1);
    t.set_colors(base());
    feed(&mut t, b"\x1b]10;#223344;rgb:0/f/00;#ee11aa\x07");
    let mut next = base();
    next.cursor = [42; 3];
    t.set_colors(next);
    assert_eq!(
        feed(&mut t, b"\x1b]10;?;?;?\x07"),
        [
            reply("\x1b]10;rgb:2222/3333/4444\x07"),
            reply("\x1b]11;rgb:0000/ffff/0000\x07"),
            reply("\x1b]12;rgb:eeee/1111/aaaa\x07")
        ]
    );
    assert_eq!(
        feed(&mut t, b"\x1b]112\x07\x1b]12;?\x07"),
        [reply("\x1b]12;rgb:2a2a/2a2a/2a2a\x07")]
    );
    assert_eq!(
        feed(&mut t, b"\x1bc\x1b]10;?;?\x07"),
        [
            witty_vt::Event::Reset,
            reply("\x1b]10;rgb:0101/0202/0303\x07"),
            reply("\x1b]11;rgb:0404/0505/0606\x07")
        ]
    );
}

#[test]
fn invalid_specifications_never_replace_an_existing_override() {
    let mut t = terminal(3, 1);
    feed(&mut t, b"\x1b]10;#001122\x07");
    for invalid in [
        "rgb:/1/2",
        "rgb:1/+2/3",
        "#gg0000",
        "#11223",
        "rgb:00000/0/0",
        "rgb:1/2/3/4",
    ] {
        feed(&mut t, format!("\x1b]10;{invalid}\x07").as_bytes());
    }
    assert_eq!(
        feed(&mut t, b"\x1b]10;?\x07"),
        [reply("\x1b]10;rgb:0000/1111/2222\x07")]
    );
    assert_eq!(feed(&mut t, b"\x1b]4;256;?;garbage;?\x07"), []);
}

#[test]
fn a_single_osc_cannot_amplify_more_than_one_whole_palette() {
    let mut t = terminal(3, 1);
    let sent = format!("\x1b]4;{}0;?\x07", "0;?;".repeat(256));
    assert_eq!(feed(&mut t, sent.as_bytes()).len(), 256);
}

#[test]
fn status_policy_applies_to_color_queries_and_theme_notifications() {
    use witty_vt::{Config, ReplyKind, ReplyKinds, Size};
    let mut c = Config::new(Size::new(3, 1));
    c.replies = ReplyKinds::V1_DEFAULT.without(ReplyKind::Status);
    let mut t = crate::support::terminal_with(c);
    t.set_colors(base());
    assert_eq!(
        feed(&mut t, b"\x1b]10;?\x07\x1b]4;0;?\x07\x1b[?2031h\x1b[?996n"),
        []
    );
    assert_eq!(
        t.set_colors(TerminalColors {
            light: false,
            ..base()
        }),
        None
    );
}

#[test]
fn a_handoff_in_an_osc_keeps_the_override_and_the_pending_query() {
    let mut source = terminal(10, 2);
    source.set_colors(base());
    feed(&mut source, b"\x1b]11;#663300\x07\x1b]11;?\x1b");
    let mut target = terminal(10, 2);
    target.set_colors(TerminalColors {
        background: [0xff; 3],
        ..base()
    });
    assert_eq!(feed(&mut target, &source.state_as_vt()), []);
    assert_eq!(
        feed(&mut target, b"\\"),
        [reply("\x1b]11;rgb:6666/3333/0000\x1b\\")]
    );
    assert_eq!(
        feed(&mut target, b"\x1b]111\x07\x1b]11;?\x07"),
        [reply("\x1b]11;rgb:ffff/ffff/ffff\x07")]
    );
}
