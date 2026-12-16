//! Input while another thread holds the terminal's lock, as its PTY reader does for each parse: the router writes
//! it at once, in the order sent, encoded with the modes of the last finished read.
#![allow(clippy::expect_used)]

mod common;

use common::locking::Locking;
use common::{LIVENESS, TestClient, attach, print_and_wait, script, typed, written};
use jetty_protocol::{
    ClientMsg, KeyCode, KeyEvent, KeyKind, KeyName, MAX_PASTE, MouseEvent, MouseKind, TerminalId,
    WireText,
};

/// A press of `code`, which types `text`.
fn key(t: u64, code: KeyCode, text: &str) -> ClientMsg {
    let mut event = KeyEvent::new(code, KeyKind::Press);
    event.text = WireText::try_new(text).expect("within the cap");
    ClientMsg::Key {
        term: TerminalId::from(t),
        event,
    }
}

fn char_key(t: u64, c: char) -> ClientMsg {
    key(t, KeyCode::Char(c), &c.to_string())
}

fn named_key(t: u64, name: KeyName) -> ClientMsg {
    key(t, KeyCode::Named(name), "")
}

/// `kind` with the left button at the fifth column of the first row.
fn mouse(t: u64, kind: MouseKind) -> ClientMsg {
    ClientMsg::Mouse {
        term: TerminalId::from(t),
        event: MouseEvent {
            kind,
            col: 4,
            ..MouseEvent::default()
        },
    }
}

fn focus(t: u64, focused: bool) -> ClientMsg {
    ClientMsg::FocusReport {
        term: TerminalId::from(t),
        focused,
    }
}

/// `c` opens a tab beside its first and has the view that shows it: the router handled all `c` sent before.
fn open_tab(c: &mut TestClient) {
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2);
}

#[test]
fn typing_does_not_wait_for_the_terminal_lock() {
    let f = Locking::start();
    let (mut a, t) = attach(&f.server);
    let (mut b, other) = attach(&f.server);
    let state = f.state(t);

    let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
    a.send(&char_key(t, 'k'));
    open_tab(&mut a);
    b.type_str(other, "echo b\n");
    open_tab(&mut b);
    let to_locked = written(&f.spawner, t);
    let to_other = written(&f.spawner, other);
    drop(guard);

    assert_eq!(to_locked, "k");
    assert_eq!(to_other, "echo b\n");
}

/// Turns on focus reports, bracketed paste and clicks as SGR reports.
const REPORTS: &str = "\x1b[?1004h\x1b[?2004h\x1b[?1000h\x1b[?1006h";

/// One of each kind of input to terminal `t`, with a paste as large as a window may send, and the bytes each sends a
/// program that set [`REPORTS`].
fn every_input(t: u64) -> Vec<(ClientMsg, Vec<u8>)> {
    let term = TerminalId::from(t);
    // No two neighbouring stretches alike, so a lost or moved piece shows.
    let big: String = (0..MAX_PASTE)
        .map(|i| char::from(b'a' + u8::try_from((i + i / 4096) % 26).expect("a letter")))
        .collect();
    let bracketed = |body: &str| format!("\x1b[200~{body}\x1b[201~").into_bytes();
    let paste = bracketed(&big);
    vec![
        (focus(t, false), b"\x1b[O".to_vec()),
        (char_key(t, 'a'), b"a".to_vec()),
        (
            ClientMsg::Paste {
                term,
                text: WireText::try_new(big).expect("at the cap"),
            },
            paste,
        ),
        (char_key(t, 'b'), b"b".to_vec()),
        (
            ClientMsg::PasteRaw {
                term,
                text: WireText::try_new("x\x01y").expect("within the cap"),
            },
            bracketed("x\x01y"),
        ),
        (mouse(t, MouseKind::Press), b"\x1b[<0;5;1M".to_vec()),
        (mouse(t, MouseKind::Release), b"\x1b[<0;5;1m".to_vec()),
        (
            ClientMsg::Text {
                term,
                text: typed("日本"),
            },
            "日本".as_bytes().to_vec(),
        ),
        (focus(t, true), b"\x1b[I".to_vec()),
    ]
}

/// `got` is `want`; else fails with the bytes around the first difference, not the whole of both.
#[track_caller]
fn assert_same_bytes(got: &[u8], want: &[u8]) {
    let Some(at) = (0..got.len().max(want.len())).find(|&i| got.get(i) != want.get(i)) else {
        return;
    };
    let around = |bytes: &[u8]| {
        let from = at.saturating_sub(20).min(bytes.len());
        let to = (at + 40).min(bytes.len());
        String::from_utf8_lossy(&bytes[from..to]).into_owned()
    };
    panic!(
        "{} bytes, want {}; from byte {at} they differ: got {:?}, want {:?}",
        got.len(),
        want.len(),
        around(got),
        around(want)
    );
}

#[test]
fn input_keeps_its_order_while_the_terminal_is_locked() {
    let f = Locking::start();
    let (mut c, t) = attach(&f.server);
    let shell = script(&f.spawner, t);
    shell.output(REPORTS.as_bytes());
    let inputs = every_input(t);
    let state = f.state(t);

    let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
    for (msg, _) in &inputs {
        c.send(msg);
    }
    open_tab(&mut c);
    let got = shell.take_written();
    drop(guard);

    let want: Vec<u8> = inputs.into_iter().flat_map(|(_, bytes)| bytes).collect();
    assert_same_bytes(&got, &want);
}

/// The terminal's window and one that previews it send the same input in turn. A `Sync` after each message fixes the
/// order in which the router gets them.
#[test]
fn two_windows_input_keeps_its_order_while_the_terminal_is_locked() {
    let f = Locking::start();
    let (mut holder, t) = attach(&f.server);
    let (mut previewer, _) = attach(&f.server);
    previewer.send(&ClientMsg::SubscribeOverview { on: true });
    previewer.send(&ClientMsg::Preview {
        term: Some(TerminalId::from(t)),
    });
    let shell = script(&f.spawner, t);
    shell.output(REPORTS.as_bytes());
    print_and_wait(&mut previewer, &f.spawner, t, "ready");
    let inputs = every_input(t);
    let state = f.state(t);

    let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
    for (msg, _) in &inputs {
        for c in [&mut holder, &mut previewer] {
            c.send(msg);
            c.sync();
        }
    }
    let got = shell.take_written();
    drop(guard);

    let mut want = Vec::new();
    for (msg, bytes) in inputs {
        want.extend_from_slice(&bytes);
        // A preview takes typing, not clicks.
        if !matches!(msg, ClientMsg::Mouse { .. }) {
            want.extend_from_slice(&bytes);
        }
    }
    assert_same_bytes(&got, &want);
}

/// Each mode change comes in one output with a letter. Once the window's screen shows the letter, input is encoded
/// with that change.
#[test]
fn a_key_after_a_frame_uses_that_frames_modes() {
    let f = Locking::start();
    let (mut c, t) = attach(&f.server);
    let up = named_key(t, KeyName::Up);
    let escape = named_key(t, KeyName::Escape);
    let wheel = mouse(t, MouseKind::WheelUp);
    let steps = [
        // Application cursor keys.
        ("\x1b[?1h", "A", &up, "\x1bOA"),
        ("\x1b[?1l", "B", &up, "\x1b[A"),
        // The kitty keyboard flags.
        ("\x1b[>1u", "C", &escape, "\x1b[27u"),
        ("\x1b[<u", "D", &escape, "\x1b"),
        // The wheel as arrow keys, on the alternate screen only.
        ("\x1b[?1007h", "E", &wheel, ""),
        ("\x1b[?1049h", "F", &wheel, "\x1b[A"),
        ("\x1b[?1007l", "G", &wheel, ""),
        ("\x1b[?1007h", "H", &wheel, "\x1b[A"),
        ("\x1b[?1049l", "I", &wheel, ""),
    ];
    for (modes, letter, input, bytes) in steps {
        script(&f.spawner, t).output(format!("{modes}{letter}").as_bytes());
        c.wait_screen(t, letter);
        c.send(input);
        c.sync();
        assert_eq!(written(&f.spawner, t), bytes, "after {modes:?}");
    }
}
