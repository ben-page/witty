//! What a window sends while another thread holds its terminal's lock, as the PTY reader does for each parse. The router
//! waits for no terminal. It writes input at once, in the order sent, encoded with the modes of the last finished read.
//! A scroll or a resize waits on the window's own session, and nothing else of that window or of another waits with it
//! but what must come after it.
#![allow(clippy::expect_used)]

mod common;

use common::locking::Locking;
use common::{
    ClientOptions, LIVENESS, TestClient, active_terms, attach, pos, print_and_wait, scratch_of,
    script, type_reaches, typed, written,
};
use jetty_protocol::{
    AttachTo, ClientMsg, KeyCode, KeyEvent, KeyKind, KeyName, MAX_PASTE, MouseEvent, MouseKind,
    Pos, PosRange, ServerMsg, TerminalId, WireText,
};
use jetty_server::QueueBudget;
use jetty_term::TermState;
use jetty_term::ports::SharedTerm;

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

/// A size no terminal here starts at.
const BIG: (u16, u16) = (100, 40);

fn resize(t: u64) -> ClientMsg {
    ClientMsg::Resize {
        term: TerminalId::from(t),
        cols: BIG.0,
        rows: BIG.1,
    }
}

fn size(state: &SharedTerm) -> (u16, u16) {
    state.with(|s| s.size())
}

fn offset(state: &SharedTerm) -> u32 {
    state.with(|s| s.viewport_offset())
}

/// Prints sixty numbered lines on `c`'s terminal `t`, more than its screen holds, and scrolls 7 rows back.
fn scrolled_back(f: &Locking, c: &mut TestClient, t: u64) {
    let lines: Vec<u8> = (100..160)
        .flat_map(|n| format!("L{n}\r\n").into_bytes())
        .collect();
    script(&f.spawner, t).output(&lines);
    c.wait_screen(t, "L159");
    c.send(&ClientMsg::ScrollToOffset {
        term: TerminalId::from(t),
        offset: 7,
    });
    c.wait_update(t, |u| u.viewport_offset == 7);
}

/// What a terminal of [`scrolled_back`] is like once a command was applied, and not before.
type Applied = fn(&TermState) -> bool;

/// Every command that waits for terminal `t`'s lock. `oldest` is the first position the terminal holds.
fn locking_commands(t: u64, oldest: Pos) -> [(ClientMsg, Applied); 5] {
    let term = TerminalId::from(t);
    [
        (resize(t), |s| s.size() == BIG),
        (ClientMsg::Scroll { term, delta: 3 }, |s| {
            s.viewport_offset() == 10
        }),
        (ClientMsg::ScrollToBottom { term }, |s| {
            s.viewport_offset() == 0
        }),
        (ClientMsg::ScrollTo { term, at: oldest }, |s| {
            s.viewport_offset() == s.history()
        }),
        (ClientMsg::ScrollToOffset { term, offset: 20 }, |s| {
            s.viewport_offset() == 20
        }),
    ]
}

#[test]
fn router_stays_responsive_while_a_terminal_lock_is_held() {
    for n in 0..5 {
        let f = Locking::start();
        let (mut a, t) = attach(&f.server);
        let (mut b, other) = attach(&f.server);
        scrolled_back(&f, &mut a, t);
        let (command, applied) = locking_commands(t, a.oldest[&t])[n].clone();
        let state = f.state(t);

        let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
        a.send(&command);
        open_tab(&mut a);
        b.type_str(other, "echo b\n");
        b.send(&resize(other));
        open_tab(&mut b);
        b.sync();
        let to_other = written(&f.spawner, other);
        let other_size = size(&f.state(other));
        let early = applied(&guard);
        drop(guard);
        a.sync();

        assert_eq!(to_other, "echo b\n", "{command:?}");
        assert_eq!(other_size, BIG, "{command:?}");
        assert!(!early, "{command:?} was applied under another's lock");
        assert!(state.with(|s| applied(s)), "{command:?} was not applied");
    }
}

#[test]
fn a_selection_after_a_scroll_reads_its_text() {
    let f = Locking::start();
    let (mut c, t) = attach(&f.server);
    scrolled_back(&f, &mut c, t);
    let top = c.screen_rows(t)[0].trim_end().to_owned();
    assert!(top.starts_with('L'), "the top row: {top:?}");
    let range = PosRange::new(pos(&c, t, 0, 0), pos(&c, t, 0, 79));
    let term = TerminalId::from(t);
    let state = f.state(t);

    let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
    c.send(&ClientMsg::Scroll { term, delta: 3 });
    c.send(&ClientMsg::SelectRange {
        term,
        range,
        block: false,
    });
    c.send(&ClientMsg::Sync { id: 9 });
    open_tab(&mut c);
    let early = (c.selected.clone(), c.synced.clone());
    drop(guard);
    c.wait_until("the text", |c| c.selected.is_some());
    let synced = c.synced.clone();
    c.wait_until("Synced", |c| !c.synced.is_empty());

    assert_eq!(early, (None, vec![]), "answered while locked");
    assert_eq!(c.selected.as_deref().map(str::trim_end), Some(top.as_str()));
    assert_eq!(synced, [0; 0], "Synced before the text");
    assert_eq!((c.synced.as_slice(), offset(&state)), (&[9][..], 10));
}

#[test]
fn resize_of_a_background_terminal_applies() {
    let f = Locking::start();
    let (mut a, t) = attach(&f.server);
    a.send(&ClientMsg::ToggleScratch);
    a.wait_workspace(|w| scratch_of(w).is_some_and(|(_, shown)| shown));
    a.send(&ClientMsg::ToggleScratch);
    let ws = a.wait_workspace(|w| scratch_of(w).is_some_and(|(_, shown)| !shown));
    let (scratch, _) = scratch_of(&ws).expect("a scratch terminal");
    open_tab(&mut a);
    for background in [t, scratch] {
        a.send(&resize(background));
        a.sync();
        assert_eq!(size(&f.state(background)), BIG, "terminal {background}");
    }

    // Another window previews one that its own window does not show.
    let third = {
        a.send(&ClientMsg::NewTab { cwd_from: None });
        let ws = a.wait_workspace(|w| w.tabs.len() == 3);
        active_terms(&ws)[0]
    };
    a.send(&ClientMsg::SelectTab {
        tab: a.workspace.as_ref().expect("a workspace").tabs[0].id,
    });
    a.wait_workspace(|w| w.active_tab == 0);
    let (mut b, _) = attach(&f.server);
    b.send(&ClientMsg::SubscribeOverview { on: true });
    b.send(&ClientMsg::Preview {
        term: Some(TerminalId::from(third)),
    });
    b.wait_until("the preview", |c| c.size_of(third).is_some());
    a.send(&resize(third));
    let (_, update) = b.wait_update(third, |u| (u.cols, u.rows) == BIG);
    assert!(update.full, "{update:?}");
    assert_eq!(update.changed.len(), usize::from(BIG.1));
}

#[test]
fn command_after_terminal_exit_is_harmless() {
    for closed_by_the_window in [true, false] {
        let f = Locking::start();
        let (mut c, t) = attach(&f.server);
        let state = f.state(t);
        let before = size(&state);

        let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
        c.send(&resize(t));
        // The router has handed the resize over once it shows the new tab.
        open_tab(&mut c);
        if closed_by_the_window {
            c.send(&ClientMsg::CloseTerminal {
                term: TerminalId::from(t),
            });
        } else {
            script(&f.spawner, t).exit(Some(0));
        }
        let ws = c.wait_workspace(|w| w.tabs.len() == 1);
        drop(guard);
        c.sync();

        let left = active_terms(&ws)[0];
        assert_ne!(left, t);
        assert_eq!(size(&state), before, "resized after its end");
        assert_eq!(c.notices, [""; 0]);
        type_reaches(&mut c, &f.spawner, left, "echo alive\n");
    }
}

#[test]
fn a_close_while_an_op_waits_ends_the_window() {
    let f = Locking::start();
    let (mut c, t) = attach(&f.server);
    scrolled_back(&f, &mut c, t);
    let term = TerminalId::from(t);
    let state = f.state(t);

    let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
    c.send(&ClientMsg::Scroll { term, delta: 3 });
    c.send(&ClientMsg::Sync { id: 9 });
    c.send(&ClientMsg::CloseTerminal { term });
    c.wait_for("WindowClosed", |_, m| matches!(m, ServerMsg::WindowClosed));
    let synced = c.synced.clone();
    drop(guard);

    assert_eq!(synced, [9], "answered before the last message");
    assert_eq!(offset(&state), 7, "scrolled after the close");
}

/// A window that floods scrolls of a locked terminal is dropped once they are over its budget, as one that floods
/// queries is (`a_window_flooding_queries_without_reading_is_dropped`): each is counted until it is done.
#[test]
fn terminal_ops_count_against_the_queue_budget() {
    let f = Locking::start_with(|cfg| {
        cfg.queue_budget = QueueBudget {
            bytes: 1024 * 1024,
            msgs: 64,
        };
    });
    let (mut b, b_term) = attach(&f.server);
    let x = f.server.connect_with(ClientOptions {
        read: false,
        attach: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        ..ClientOptions::default()
    });
    let view = x.workspace.as_ref().expect("a workspace");
    let (ws, t) = (view.id, active_terms(view)[0]);
    let state = f.state(t);

    let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
    for _ in 0..20_000 {
        let scroll = ClientMsg::Scroll {
            term: TerminalId::from(t),
            delta: 1,
        };
        if x.try_send(&scroll).is_err() {
            break; // already dropped
        }
    }
    b.wait_until("the window flooding scrolls dropped", |c| {
        c.workspaces
            .as_ref()
            .is_some_and(|l| l.iter().any(|s| s.id == ws && !s.shown))
    });
    drop(guard);
    // Another window still works.
    type_reaches(&mut b, &f.spawner, b_term, "echo alive\n");
}
