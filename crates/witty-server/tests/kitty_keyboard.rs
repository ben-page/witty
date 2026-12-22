//! The `[keyboard] kitty_protocol` switch, end to end: a real server and PTY, the engine encoding keys.

mod common;

use common::{TestServer, attach, run_kitty_child};

#[test]
fn kitty_on_reports_shift_enter_and_answers_the_query() {
    let server = TestServer::start();
    // `ESC [ ? 1 u` (the flags the child just set) (5 bytes) + DA1 `ESC [ ? 6 2 ; 4 ; 2 2 c` (11) + `ESC [ 1 3 ; 2 u` (7).
    let (mut c, t) = attach(&server);
    let screen = run_kitty_child(&mut c, t, 5 + 11 + 7);
    assert!(
        screen.contains(r"got:033[?1u033[?62;4;22c033[13;2u"),
        "{screen}"
    );
}

#[test]
fn kitty_off_gives_legacy_keys_and_no_query_reply() {
    let server = TestServer::start_with_config(|c| c.settings.emulator.kitty_keyboard = false);
    // DA1 (11 bytes) + `\r`.
    let (mut c, t) = attach(&server);
    let screen = run_kitty_child(&mut c, t, 11 + 1);
    assert!(screen.contains(r"got:033[?62;4;22c\r"), "{screen}");
}

/// Read the bytes from a real raw PTY. A short read or any extra reply
/// in the middle changes the hex string the child sees.
#[test]
fn version_term_and_status_reach_the_child_in_query_order() {
    use std::fmt::Write as _;
    let expected = concat!(
        "\x1bP>|Witty(",
        env!("CARGO_PKG_VERSION"),
        ")\x1b\\",
        "\x1bP1+r544e=787465726D2D323536636F6C6F72\x1b\\",
        "\x1b[0n"
    );
    let mut hex = String::new();
    for byte in expected.bytes() {
        let _ = write!(hex, "{byte:02x}");
    }
    let server = TestServer::start();
    let (mut client, term) = attach(&server);
    client.type_str(
        term,
        &format!(
            "stty raw -echo; printf '\\033[>q\\033P+q544e\\033\\\\\\033[5n'; \
        got=$(dd bs=1 count={} 2>/dev/null | od -An -v -tx1 | tr -d ' \\n'); \
        if test \"$got\" = '{hex}'; then printf 'ordered%s' 1; fi; printf 'finished%s' 1\n",
            expected.len()
        ),
    );
    client.wait_screen(term, "finished1");
    assert!(client.screen_text(term).contains("ordered1"));
}

#[test]
fn ctrl_v_reaches_the_foreground_program_in_each_keyboard_mode() {
    use witty_protocol::{ClientMsg, KeyCode, KeyEvent, KeyKind, TerminalId};

    for (enabled, count, bytes) in [
        (true, 5 + 11 + 8, r"got:033[?1u033[?62;4;22c033[118;5u"),
        (false, 11 + 1, r"got:033[?62;4;22c026"),
    ] {
        let server =
            TestServer::start_with_config(|c| c.settings.emulator.kitty_keyboard = enabled);
        let (mut c, t) = attach(&server);
        let mut event = KeyEvent::new(KeyCode::Char('v'), KeyKind::Press);
        event.mods = 4;
        let key = ClientMsg::Key {
            term: TerminalId::from(t),
            event,
        };
        let screen = common::run_kitty_key(&mut c, t, count, &key);
        assert!(screen.contains(bytes), "{screen}");
    }
}
