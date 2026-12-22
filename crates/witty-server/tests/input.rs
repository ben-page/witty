//! Host input reaches the program through the engine's encoders, and updates carry positions.
// Tests fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]

mod common;

use common::{TestClient, TestServer, attach};
use witty_protocol::{
    ClientMsg, KeyCode, KeyEvent, KeyKind, KeyName, MouseEvent, MouseKind, ScreenView, TerminalId,
};

fn key(c: char) -> KeyEvent {
    let mut e = KeyEvent::new(KeyCode::Char(c), KeyKind::Press);
    e.text = witty_protocol::WireText::cut(c.to_string());
    e
}

fn enter() -> KeyEvent {
    KeyEvent::new(KeyCode::Named(KeyName::Enter), KeyKind::Press)
}

fn send_key(c: &TestClient, t: u64, event: KeyEvent) {
    c.send(&ClientMsg::Key {
        term: TerminalId::from(t),
        event,
    });
}

#[test]
fn key_events_type_a_command() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    for ch in "echo $((40+2))".chars() {
        send_key(&c, t, key(ch));
    }
    send_key(&c, t, enter());
    c.wait_screen(t, "42");
}

#[test]
fn a_release_alone_types_nothing() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    let mut release = key('q');
    release.kind = KeyKind::Release;
    send_key(&c, t, release);
    c.type_str(t, "echo z1\n");
    c.wait_screen(t, "z1");
    assert!(!c.screen_text(t).contains("qecho"), "{}", c.screen_text(t));
}

#[test]
fn text_is_typed_as_given() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    // `cat` must be running before the text arrives, or a busy shell can
    // read it as part of its own command line.
    c.type_str(t, "echo r$((1+1)); cat\n");
    c.wait_screen(t, "r2");
    c.send(&ClientMsg::Text {
        term: TerminalId::from(t),
        text: witty_protocol::WireText::try_new("日本".to_owned()).expect("within the cap"),
    });
    send_key(&c, t, enter());
    c.wait_until("the echo and cat's copy", |c| {
        c.screen_text(t).matches("日本").count() == 2
    });
}

#[test]
fn paste_is_bracketed_by_the_engine() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    c.type_str(t, "printf '\\033[?2004h'; echo r$((1+1)); cat -v\n");
    c.wait_screen(t, "r2");
    c.send(&ClientMsg::Paste {
        term: TerminalId::from(t),
        text: witty_protocol::WireText::try_new("hi".to_owned()).expect("within the cap"),
    });
    send_key(&c, t, enter());
    c.wait_screen(t, "^[[200~hi^[[201~");
}

#[test]
fn paste_raw_keeps_controls_inside_the_bracket() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    c.type_str(t, "printf '\\033[?2004h'; echo r$((1+1)); cat -v\n");
    c.wait_screen(t, "r2");
    c.send(&ClientMsg::PasteRaw {
        term: TerminalId::from(t),
        text: witty_protocol::WireText::try_new("a\x01b".to_owned()).expect("within the cap"),
    });
    send_key(&c, t, enter());
    c.wait_screen(t, "^[[200~a^Ab^[[201~");
}

fn focus(c: &TestClient, t: u64) {
    c.send(&ClientMsg::FocusReport {
        term: TerminalId::from(t),
        focused: true,
    });
}

#[test]
fn focus_is_not_reported_to_a_program_that_did_not_ask() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    c.type_str(t, "echo r$((1+1)); cat -v\n");
    c.wait_screen(t, "r2");
    focus(&c, t);
    c.type_str(t, "f1\n");
    // The tty's echo and cat's copy.
    c.wait_until("cat's copy", |c| {
        c.screen_text(t).matches("f1").count() == 2
    });
    assert!(!c.screen_text(t).contains("^[[I"), "{}", c.screen_text(t));
}

#[test]
fn focus_is_reported_to_a_program_that_asked() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    c.type_str(t, "printf '\\033[?1004h'; echo r$((1+1)); cat -v\n");
    c.wait_screen(t, "r2");
    focus(&c, t);
    c.type_str(t, "f2\n");
    c.wait_screen(t, "^[[If2");
}

#[test]
fn mouse_reports_come_from_the_engine() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    c.type_str(
        t,
        "printf '\\033[?1000h\\033[?1006h'; echo r$((1+1)); cat -v\n",
    );
    c.wait_screen(t, "r2");
    let mut press = MouseEvent::default();
    press.kind = MouseKind::Press;
    press.button = 0;
    press.col = 4;
    press.row = 0;
    c.send(&ClientMsg::Mouse {
        term: TerminalId::from(t),
        event: press,
    });
    send_key(&c, t, enter());
    c.wait_screen(t, "^[[<0;5;1M");
}

#[test]
fn updates_carry_row_starts() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    c.wait_update(t, |u| {
        u.row_starts
            .as_ref()
            .is_some_and(|s| s.len() == usize::from(u.rows))
            && u.oldest.screen == ScreenView::Primary
    });
}

#[test]
fn broadcast_checks_the_review_and_encodes_each_recipient_once() {
    use common::{leaves, script, written};
    use witty_protocol::{BroadcastChoice::*, BroadcastInput, SplitDir, StatusView, WireText};
    let (server, spawner) = TestServer::scripted();
    let (mut c, first) = attach(&server);
    c.send(&ClientMsg::Split {
        term: TerminalId(first),
        dir: SplitDir::Right,
    });
    let view = c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    let second = leaves(&view.tabs[0])[1];
    let panes = [
        (TerminalId(first), Selected),
        (TerminalId(second), Selected),
    ];
    let msg = |members: [_; 2], input| ClientMsg::Broadcast {
        tab: view.tabs[0].id,
        focused: view.tabs[0].focused().expect("focused pane"),
        members: members.into(),
        input,
    };
    let typed = || BroadcastInput::Text(WireText::cut("a".to_owned()));
    let (mut other, _) = attach(&server);
    other.send(&ClientMsg::WindowFocused { focused: true });
    other.send(&msg(panes, typed()));
    other.sync();
    c.send(&ClientMsg::WindowFocused { focused: false });
    c.send(&msg(panes, typed()));
    c.send(&ClientMsg::WindowFocused { focused: true });
    c.send(&msg([panes[0], panes[0]], typed()));
    c.send(&msg([panes[0], (panes[1].0, Unchecked)], typed()));
    script(&spawner, first).output(b"\x1b[?2004hready");
    c.wait_screen(first, "ready");
    // The first program has stopped reading. The router must still
    // deliver every event to the second before we drain the first.
    script(&spawner, first).stall_input();
    c.send(&msg(panes, typed()));
    c.send(&msg(panes, BroadcastInput::Key(key('b'))));
    c.send(&msg(
        panes,
        BroadcastInput::Paste(WireText::cut("xyz".to_owned())),
    ));
    c.sync();
    assert_eq!(written(&spawner, second), "abxyz");
    assert_eq!(written(&spawner, first), "ab\x1b[200~xyz\x1b[201~");

    script(&spawner, first).output(b"\x1b]7501;state=blocked:app=demo\x1b\\");
    c.wait_workspace(|w| w.tabs[0].status == StatusView::NeedsYou);
    c.send(&msg(panes, typed()));
    c.send(&ClientMsg::Split {
        term: TerminalId(second),
        dir: SplitDir::Down,
    });
    c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 3);
    c.send(&msg(panes, typed()));
    c.sync();
    assert_eq!(written(&spawner, first), "");
    assert_eq!(written(&spawner, second), "");
}
