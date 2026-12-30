//! The server follows `config.toml` while it runs: what a `LiveSettings` changes, end to end, on scripted
//! terminals.

#![allow(clippy::expect_used)]
mod common;

use std::time::Duration;

use common::{PROGRAM, TestServer, active_terms, attach, script, spec_of};
use witty_core::StatusThresholds;
use witty_protocol::{ClientMsg, KeyCode, KeyEvent, KeyKind, KeyName, StatusView, TerminalId};
use witty_server::LiveSettings;
use witty_term::ports::EmulatorSettings;

/// What each test's server starts with: the starting point of each change.
fn base() -> LiveSettings {
    LiveSettings {
        shell: vec!["/bin/sh".into()],
        fallback_shells: Vec::new(),
        emulator: EmulatorSettings {
            colors: None,
            scrollback: 1000,
            kitty_keyboard: true,
            grapheme_clustering: false,
        },
        shell_integration: true,
        status: StatusThresholds::default(),
        helper_wanted: true,
        schemes: std::collections::HashMap::new(),
        clipboard_writes: witty_server::ClipboardWrites::default(),
        pause_after: 6,
    }
}

/// A command start mark, as a shell's integration prints it before a command runs.
const COMMAND_START: &[u8] = b"\x1b]133;C\x1b\\";

/// What a program that turns the kitty protocol on (`CSI > 1 u`) and asks for its flags and DA1 prints.
const KITTY_QUERIES: &[u8] = b"\x1b[>1u\x1b[?u\x1b[c";

/// Shift+Enter, pressed in terminal `t`.
fn shift_enter(t: u64) -> ClientMsg {
    let mut event = KeyEvent::new(KeyCode::Named(KeyName::Enter), KeyKind::Press);
    event.mods = 1;
    ClientMsg::Key {
        term: TerminalId::from(t),
        event,
    }
}

/// Runs the kitty queries in scripted terminal `t`, then presses Shift+Enter: what the terminal answered and
/// what the key wrote, as text (escapes as `\e`).
fn kitty_round_trip(
    c: &mut common::TestClient,
    spawner: &witty_pty::testing::ScriptedSpawner,
    t: u64,
) -> String {
    let s = script(spawner, t);
    s.output(KITTY_QUERIES);
    c.send(&shift_enter(t));
    c.sync();
    let mut got = s.take_replies();
    got.extend(s.take_written());
    String::from_utf8(got)
        .expect("utf-8")
        .replace('\x1b', r"\e")
}

#[test]
fn status_thresholds_follow_the_file() {
    // The server starts with a limit no wait reaches: only the new one can show Working.
    let (server, spawner, live) = TestServer::scripted_live(|cfg| {
        cfg.settings = LiveSettings {
            status: StatusThresholds {
                long_running: Duration::from_secs(3600),
                ..StatusThresholds::default()
            },
            ..base()
        };
    });
    let (mut c, t) = attach(&server);
    live.send(LiveSettings {
        status: StatusThresholds {
            long_running: Duration::from_secs(1),
            ..StatusThresholds::default()
        },
        ..base()
    })
    .expect("send");
    // A command starts and a program takes the foreground, and neither ends.
    let s = script(&spawner, t);
    s.output(COMMAND_START);
    s.set_foreground(Some(PROGRAM));
    c.wait_workspace(|w| w.tabs[0].status == StatusView::Working);
}

#[test]
fn kitty_off_applies_to_new_terminals_only() {
    let (server, spawner, live) = TestServer::scripted_live(|cfg| cfg.settings = base());
    let (mut c, first) = attach(&server);
    live.send(LiveSettings {
        emulator: EmulatorSettings {
            kitty_keyboard: false,
            ..base().emulator
        },
        ..base()
    })
    .expect("send");
    // The terminal started before the change keeps the protocol.
    let got = kitty_round_trip(&mut c, &spawner, first);
    assert_eq!(got, r"\e[?1u\e[?62;4;22c\e[13;2u");
    // A terminal started after it gets legacy keys and no reply to `CSI ? u`.
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let second = active_terms(&ws)[0];
    let got = kitty_round_trip(&mut c, &spawner, second);
    assert_eq!(got, "\\e[?62;4;22c\r");
}

#[test]
fn scrollback_and_shell_apply_to_new_terminals() {
    let (server, spawner, live) = TestServer::scripted_live(|cfg| cfg.settings = base());
    let (mut c, first) = attach(&server);
    let new_shell: Vec<String> = vec![
        "/bin/sh".into(),
        "-c".into(),
        "echo marker-$((40+2)); exec cat".into(),
    ];
    live.send(LiveSettings {
        shell: new_shell.clone(),
        emulator: EmulatorSettings {
            colors: None,
            scrollback: 77,
            ..base().emulator
        },
        shell_integration: false,
        ..base()
    })
    .expect("send");
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let second = active_terms(&ws)[0];
    assert_eq!(spec_of(&spawner, second).shell, new_shell);
    let specs = spawner.specs();
    assert_eq!(specs.len(), 2);
    assert_eq!(spec_of(&spawner, first).emulator.scrollback, 1000);
    assert_eq!(spec_of(&spawner, second).emulator.scrollback, 77);
    assert_eq!(spec_of(&spawner, first).shell, vec!["/bin/sh".to_owned()]);
}

#[test]
fn changing_the_base_scheme_notifies_a_subscriber_only_on_transition() {
    let colors = |light| witty_term::TerminalColors {
        foreground: [100; 3],
        background: [0; 3],
        cursor: [200; 3],
        selection: [100; 3],
        palette: [[0; 3]; 16],
        light,
    };
    let mut initial = base();
    initial.emulator.colors = Some(colors(false));
    let (server, spawner, live) = TestServer::scripted_live(|cfg| cfg.settings = initial.clone());
    let (mut c, t) = attach(&server);
    let terminal = script(&spawner, t);
    terminal.output(b"\x1b[?2031h\x1b[?996n");
    c.sync();
    assert_eq!(terminal.take_replies(), b"\x1b[?997;1n");
    initial.emulator.colors = Some(colors(true));
    live.send(initial.clone()).expect("light");
    c.sync();
    assert_eq!(terminal.take_replies(), b"\x1b[?997;2n");
    live.send(initial).expect("repeated light");
    c.sync();
    assert_eq!(terminal.take_replies(), b"");
}

#[test]
fn desktop_theme_applies_only_to_paired_profiles_from_a_focused_window() {
    let colors = |light| witty_term::TerminalColors {
        foreground: [100; 3],
        background: [0; 3],
        cursor: [200; 3],
        selection: [100; 3],
        palette: [[0; 3]; 16],
        light,
    };
    let (server, spawner, _live) = TestServer::scripted_live(|cfg| {
        cfg.settings = base();
        cfg.settings.emulator.colors = Some(colors(false));
        cfg.settings
            .schemes
            .insert("Follow".into(), [colors(true), colors(false)]);
    });
    let (mut c, first) = attach(&server);
    let unpaired = script(&spawner, first);
    unpaired.output(b"\x1b[?2031h");
    c.send(&ClientMsg::Launch {
        spec: witty_protocol::LaunchSpec {
            profile: witty_protocol::WireName::cut("Follow"),
            ..Default::default()
        },
        place: witty_protocol::LaunchPlace::NewTab,
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let paired = script(&spawner, active_terms(&ws)[0]);
    paired.output(b"\x1b[?2031h");
    c.send(&ClientMsg::WindowFocused { focused: false });
    c.send(&ClientMsg::DesktopTheme { light: Some(true) });
    c.sync();
    assert_eq!(paired.take_replies(), b"");
    c.send(&ClientMsg::WindowFocused { focused: true });
    c.send(&ClientMsg::DesktopTheme { light: Some(true) });
    c.sync();
    assert_eq!(paired.take_replies(), b"\x1b[?997;2n");
    assert_eq!(unpaired.take_replies(), b"");
    c.send(&ClientMsg::DesktopTheme { light: Some(true) });
    c.send(&ClientMsg::DesktopTheme { light: None });
    c.sync();
    assert_eq!(paired.take_replies(), b"\x1b[?997;1n");
}

#[test]
fn grapheme_clustering_applies_to_new_terminals_only() {
    let (server, spawner, live) = TestServer::scripted_live(|cfg| cfg.settings = base());
    let (mut c, first) = attach(&server);
    let mut settings = base();
    settings.emulator.grapheme_clustering = true;
    live.send(settings).expect("send");
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let second = active_terms(&ws)[0];
    for (id, expected) in [
        (first, "\x1b[1;5R\x1b[1;11R"),
        (second, "\x1b[1;3R\x1b[1;5R"),
    ] {
        let s = script(&spawner, id);
        s.output("👍🏽\x1b[6n👨‍👩‍👧\x1b[6n".as_bytes());
        assert_eq!(s.take_replies(), expected.as_bytes());
    }
}
