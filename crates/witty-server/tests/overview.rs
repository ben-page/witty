//! The Overview end to end: windows subscribe to it, connections without a
//! workspace (an empty window, the tray) always get it, who is looking at a
//! terminal follows window focus and the active tab, views are coalesced for
//! a slow reader, and workspace-less connections neither keep the server
//! alive nor act on a workspace beyond what the Overview offers.
//!
//! What the Overview offers: previewing, typing into and resizing any
//! terminal (the last resize received wins), revealing one (raising the
//! window that shows it), raising a workspace's window as it is, attention,
//! row actions by id, Clear all (every workspace), an empty window choosing
//! a workspace, and the tray receiving every program notification. While a
//! window's Overview is open, only its preview counts as looked at (#128).

#![allow(clippy::expect_used)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]
mod common;

use common::{
    ClientOptions, LIVENESS, TestClient, TestServer, active_terms, attach, attach_with, flush,
    hello, leaves, print_and_wait, script, set_mode, subscribe_and_sync, type_reaches, written,
};
use witty_platform::set_read_timeout;
use witty_protocol::{
    AttachTo, AttentionView, ClientEnv, ClientMsg, FrameReader, KeyCode, KeyEvent, KeyKind,
    KeyName, NotifySourceView, OverviewRequest, OverviewTerminal, OverviewView, ServerMsg,
    SplitDir, StatusView, TerminalId, WindowModeView, WireText, WireToken, WorkspaceId,
    WorkspaceView, write_msg,
};
use witty_pty::testing::ScriptedSpawner;
use witty_server::{HelperEnd, HelperExit, LiveSettings, ServerConfig};

/// A program notification titled "Build" with the body "done".
const NOTIFY: &[u8] = b"\x1b]777;notify;Build;done\x07";
/// A program setting its title to "after-notify".
const AFTER_NOTIFY: &[u8] = b"\x1b]2;after-notify\x07";

/// Terminal `t`'s status in a workspace view.
fn status_of(w: &WorkspaceView, t: u64) -> Option<StatusView> {
    w.terminals.iter().find(|v| v.id.0 == t).map(|v| v.status)
}

/// Every terminal in the Overview (tabs only).
fn terminals(v: &OverviewView) -> impl Iterator<Item = &OverviewTerminal> {
    v.workspaces
        .iter()
        .flat_map(|w| w.tabs.iter().flat_map(|t| t.terminals.iter()))
}

/// Terminal `t` in the Overview.
fn terminal(v: &OverviewView, t: u64) -> Option<&OverviewTerminal> {
    terminals(v).find(|o| o.view.id.0 == t)
}

/// Whether a row of `c`'s screen of `t` is exactly `line` (output, not the typed command).
fn has_line(c: &TestClient, t: u64, line: &str) -> bool {
    c.screen_rows(t).iter().any(|r| r.trim_end() == line)
}

/// A window with a second tab, which is active; returns it and its first tab's terminal.
fn attach_two_tabs(server: &TestServer) -> (TestClient, u64) {
    let (mut c, t) = attach(server);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2 && w.active_tab == 1);
    (c, t)
}

/// A workspace no window shows (a window attached and left), and its terminal.
fn detached_workspace(server: &TestServer) -> (WorkspaceId, u64) {
    let (mut c, t) = attach(server);
    let id = c.workspace.as_ref().expect("view").id;
    c.send(&ClientMsg::Detach);
    c.wait_eof();
    (id, t)
}

/// The workspace in `c`'s window.
fn ws_of(c: &TestClient) -> WorkspaceId {
    c.workspace.as_ref().expect("view").id
}

/// Whether the Overview shows workspace `id` detached.
fn is_detached(v: &OverviewView, id: WorkspaceId) -> bool {
    v.workspaces
        .iter()
        .any(|w| w.id == id && w.window.is_none())
}

fn preview(c: &TestClient, t: Option<u64>) {
    c.send(&ClientMsg::Preview {
        term: t.map(TerminalId::from),
    });
}

/// Terminals the Overview says someone is looking at, in view order.
fn looking(v: &OverviewView) -> Vec<u64> {
    v.workspaces
        .iter()
        .flat_map(|w| w.tabs.iter().flat_map(|t| t.terminals.iter()))
        .filter(|t| t.looking)
        .map(|t| t.view.id.0)
        .collect()
}

/// Whether any tab in the Overview has this title.
fn has_tab_titled(v: &OverviewView, title: &str) -> bool {
    v.workspaces
        .iter()
        .flat_map(|w| w.tabs.iter())
        .any(|t| t.title == title)
}

#[test]
fn subscribed_window_sees_every_workspace() {
    let (server, _) = TestServer::scripted();
    let (mut a, _) = attach(&server);
    let (mut b, _) = attach(&server);
    let a_ws = a.workspace.as_ref().expect("view").id;
    let b_ws = b.workspace.as_ref().expect("view").id;
    b.send(&ClientMsg::Detach);
    b.wait_eof();

    a.send(&ClientMsg::SubscribeOverview { on: true });
    let v = a.wait_overview(|v| {
        v.workspaces.len() == 2 && v.workspaces.iter().any(|w| w.window.is_none())
    });
    let shown = v.workspaces.iter().find(|w| w.id == a_ws).expect("a's");
    let gone = v.workspaces.iter().find(|w| w.id == b_ws).expect("b's");
    assert!(shown.window.is_some());
    assert_eq!(gone.window, None);
    assert!(gone.detached_at_unix.is_some());
    assert_eq!(gone.tabs.len(), 1);

    // Unsubscribed, a rename reaches the window's workspace view only.
    a.send(&ClientMsg::SubscribeOverview { on: false });
    let tab = a.workspace.as_ref().expect("view").tabs[0].id;
    a.send(&ClientMsg::RenameTab {
        tab,
        title: Some(witty_protocol::WireName::cut("renamed")),
    });
    a.wait_workspace(|w| w.tabs[0].title == "renamed");
    a.sync();
    assert!(
        !a.overview
            .as_ref()
            .is_some_and(|v| has_tab_titled(v, "renamed")),
        "no Overview after unsubscribing"
    );
}

#[test]
fn empty_window_and_tray_do_not_keep_the_server_alive() {
    let (mut server, _) = TestServer::scripted();
    let (real, _) = attach(&server);
    let mut empty = attach_with(&server, AttachTo::Overview);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    // Both are subscribed from the start and see the real window's workspace.
    empty.wait_overview(|v| v.workspaces.len() == 1);
    tray.wait_overview(|v| v.workspaces.len() == 1);
    empty.wait_until("Recently closed", |c| c.closed.is_some());

    real.send(&ClientMsg::QuitAll);
    server.wait_exit();
    empty.wait_eof();
    tray.wait_eof();
}

#[test]
fn looking_follows_window_focus_and_active_tab() {
    let (server, _) = TestServer::scripted();
    let (mut a, t1) = attach(&server);
    // Watched from the tray: a window's own Overview covers its panes (#128).
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    let v = tray.wait_overview(|v| v.workspaces.len() == 1);
    assert_eq!(looking(&v), Vec::<u64>::new(), "an unfocused window");

    a.send(&ClientMsg::WindowFocused { focused: true });
    tray.wait_overview(|v| looking(v) == [t1]);

    a.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = a.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = active_terms(&ws)[0];
    tray.wait_overview(|v| looking(v) == [t2]);

    let first_tab = a.workspace.as_ref().expect("view").tabs[0].id;

    a.send(&ClientMsg::SelectTab { tab: first_tab });
    tray.wait_overview(|v| looking(v) == [t1]);

    // An empty window, focused, previews nothing: it looks at nothing.
    let mut empty = attach_with(&server, AttachTo::Overview);
    empty.send(&ClientMsg::WindowFocused { focused: true });
    a.send(&ClientMsg::WindowFocused { focused: false });
    tray.wait_overview(|v| looking(v).is_empty());
    empty.wait_overview(|v| looking(v).is_empty());
}

#[test]
fn views_are_coalesced() {
    const TABS: usize = 16;
    const RENAMES: usize = 50;
    let (server, _) = TestServer::scripted();
    let (mut a, _) = attach(&server);
    for _ in 1..TABS {
        a.send(&ClientMsg::NewTab { cwd_from: None });
    }
    let ws = a.wait_workspace(|w| w.tabs.len() == TABS);
    // Big titles make each Overview large (about 1 KiB a tab), so a reader
    // that has stopped fills the socket and the views wait in the outbox.
    let big = |i: usize| format!("{i:03}{}", "\u{1f600}".repeat(253));
    for (i, tab) in ws.tabs.iter().enumerate() {
        a.send(&ClientMsg::RenameTab {
            tab: tab.id,
            title: Some(witty_protocol::WireName::try_new(big(900 + i)).expect("within the cap")),
        });
    }
    let last_setup = big(900 + TABS - 1);
    a.wait_workspace(|w| w.tabs[TABS - 1].title == last_setup);

    // A subscriber that reads its first Overview (so it is attached), then
    // nothing until every rename is applied.
    let stream = server.raw_stream();
    write_msg(&mut &stream, &hello()).expect("hello");
    let attach_msg = ClientMsg::Attach {
        to: AttachTo::Overview,
        launch: None,
        env: Box::default(),
    };
    write_msg(&mut &stream, &attach_msg).expect("attach");
    set_read_timeout(&stream, Some(LIVENESS)).expect("timeout");
    let mut reader = FrameReader::new(&stream);
    while !matches!(
        reader.read_msg::<ServerMsg>().expect("read").expect("eof"),
        ServerMsg::Overview(_)
    ) {}

    let tab0 = ws.tabs[0].id;
    for i in 0..RENAMES {
        a.send(&ClientMsg::RenameTab {
            tab: tab0,
            title: Some(witty_protocol::WireName::try_new(big(i)).expect("within the cap")),
        });
    }
    let last = big(RENAMES - 1);
    a.wait_workspace(|w| w.tabs[0].title == last);

    let mut overviews = 0;
    loop {
        if let ServerMsg::Overview(v) = reader.read_msg::<ServerMsg>().expect("read").expect("eof")
        {
            overviews += 1;
            if v.workspaces[0].tabs[0].title == last {
                break;
            }
        }
    }
    assert!(
        overviews <= RENAMES / 2,
        "{overviews} Overviews for {RENAMES} renames"
    );
}

#[test]
fn empty_window_commands_for_workspaces_are_ignored() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, t) = attach(&server);
    a.wait_until("first update", |c| c.size_of(t).is_some());
    let size = a.size_of(t);
    let mut empty = attach_with(&server, AttachTo::Overview);
    empty.wait_overview(|v| v.workspaces.len() == 1);
    let term = TerminalId::from(t);
    empty.send(&ClientMsg::NewTab { cwd_from: None });
    empty.send(&ClientMsg::Resize {
        term,
        cols: 100,
        rows: 40,
        cell_px: None,
    });
    empty.send(&ClientMsg::Scroll { term, delta: 5 });
    // Answered after the commands above: the window is still connected.
    let before = empty.overviews;
    empty.send(&ClientMsg::SubscribeOverview { on: true });
    empty.wait_until("a fresh Overview", |c| c.overviews > before);
    assert!(!empty.eof && !empty.window_closed);
    let v = empty.overview.clone().expect("overview");
    assert_eq!(v.workspaces.len(), 1, "no workspace was made");
    assert_eq!(v.workspaces[0].tabs.len(), 1, "no tab was added");
    // `empty` is synced by the fresh Overview; a resize would show in the update that prints this.
    a.sync();
    print_and_wait(&mut a, &spawner, t, "after-commands");
    assert_eq!(a.workspace.as_ref().expect("view").tabs.len(), 1);
    assert_eq!(a.size_of(t), size, "not resized");
}

#[test]
fn preview_streams_screen_and_typing_reaches_it() {
    let (server, spawner) = TestServer::scripted();
    let (mut b, tb) = attach(&server);
    let (mut a, _) = attach(&server);
    a.send(&ClientMsg::SubscribeOverview { on: true });
    preview(&a, Some(tb));
    a.wait_until("the preview's first update", |c| c.size_of(tb).is_some());

    type_reaches(&mut a, &spawner, tb, "echo preview-ok\r");
    script(&spawner, tb).output(b"preview-ok\r\n");
    a.wait_until("output on the preview", |c| has_line(c, tb, "preview-ok"));
    b.wait_until("output in the holder", |c| has_line(c, tb, "preview-ok"));

    // An empty window previews and types the same way.
    let mut e = attach_with(&server, AttachTo::Overview);
    preview(&e, Some(tb));
    e.wait_until("the preview's first update", |c| c.size_of(tb).is_some());
    type_reaches(&mut e, &spawner, tb, "echo empty-$((40+2))\r");
    script(&spawner, tb).output(b"empty-42\r\n");
    e.wait_screen(tb, "empty-42");
    b.wait_screen(tb, "empty-42");
}

#[test]
fn input_to_a_terminal_neither_shown_nor_previewed_is_dropped() {
    let (server, spawner) = TestServer::scripted();
    let (mut b, tb) = attach(&server);
    let (mut a, ta) = attach(&server);
    let intrude = |c: &TestClient, tag: &str| {
        c.type_str(tb, &format!("echo {tag}-$((40+2))\r"));
        c.send(&ClientMsg::Paste {
            term: TerminalId::from(tb),
            text: WireText::try_new(format!("echo {tag}-paste-$((40+2))\r"))
                .expect("within the cap"),
        });
    };

    // A window that neither shows nor previews `tb`.
    intrude(&a, "window");
    // One that previewed it and stopped.
    a.send(&ClientMsg::SubscribeOverview { on: true });
    preview(&a, Some(tb));
    preview(&a, None);
    intrude(&a, "stopped");
    // The router handles a connection's messages in order: once `a` is
    // synced, its input above was handled.
    a.sync();

    // An empty window previewing another terminal, whose typing reaches that one.
    let mut e = attach_with(&server, AttachTo::Overview);
    preview(&e, Some(ta));
    intrude(&e, "observer");
    type_reaches(&mut e, &spawner, ta, "echo e-sync-$((40+2))\r");

    // Sent after all of that, so an intruder's line would be written first.
    b.type_str(tb, "echo owner-$((40+2))\r");
    b.sync();
    let input = written(&spawner, tb);
    for tag in ["window", "stopped", "observer"] {
        assert!(
            !input.contains(&format!("{tag}-$((40+2))")),
            "{tag} typed:\n{input}"
        );
        assert!(
            !input.contains(&format!("{tag}-paste-$((40+2))")),
            "{tag} pasted:\n{input}"
        );
    }
    assert_eq!(input, "echo owner-$((40+2))\r");
}

/// Types `s` into terminal `t` as key events, the way the client types; `\r` is Enter.
fn key_str(c: &TestClient, t: u64, s: &str) {
    for ch in s.chars() {
        let event = if ch == '\r' {
            KeyEvent::new(KeyCode::Named(KeyName::Enter), KeyKind::Press)
        } else {
            let mut e = KeyEvent::new(KeyCode::Char(ch), KeyKind::Press);
            e.text = witty_protocol::WireText::try_new(ch.to_string()).expect("within the cap");
            e
        };
        c.send(&ClientMsg::Key {
            term: TerminalId::from(t),
            event,
        });
    }
}

#[test]
fn key_events_and_text_reach_a_previewed_terminal_only() {
    let (server, spawner) = TestServer::scripted();
    let (_b, tb) = attach(&server);
    let (mut a, _) = attach(&server);
    let text = |c: &TestClient, s: &str| {
        c.send(&ClientMsg::Text {
            term: TerminalId::from(tb),
            text: witty_protocol::WireText::try_new(s).expect("within the cap"),
        });
        key_str(c, tb, "\r");
    };

    // Neither shown nor previewed: dropped.
    key_str(&a, tb, "echo keys-out-$((40+2))\r");
    text(&a, "echo text-out-$((40+2))");

    a.send(&ClientMsg::SubscribeOverview { on: true });
    preview(&a, Some(tb));
    a.wait_until("the preview's first update", |c| c.size_of(tb).is_some());
    key_str(&a, tb, "echo keys-in-$((40+2))\r");
    a.sync();
    let mut input = written(&spawner, tb);
    assert!(input.contains("echo keys-in-$((40+2))\r"), "{input:?}");
    text(&a, "echo text-in-$((40+2))");
    a.sync();
    input += &written(&spawner, tb);
    assert!(input.contains("echo text-in-$((40+2))\r"), "{input:?}");

    // `a` sent the dropped input first, so it would have been written first.
    assert!(
        !input.contains("keys-out-$((40+2))"),
        "keys typed:\n{input}"
    );
    assert!(
        !input.contains("text-out-$((40+2))"),
        "text typed:\n{input}"
    );
}

/// The size a preview asks for in these tests: not a window's default.
const BIG: (u16, u16) = (100, 40);

fn resize(c: &TestClient, t: u64, (cols, rows): (u16, u16)) {
    c.send(&ClientMsg::Resize {
        term: TerminalId::from(t),
        cols,
        rows,
        cell_px: None,
    });
}
/// `c` opens its Overview, previews `t` and has the preview's first update.
fn preview_shown(c: &mut TestClient, t: u64) {
    c.send(&ClientMsg::SubscribeOverview { on: true });
    preview(c, Some(t));
    c.wait_until("the preview's first update", |c| c.size_of(t).is_some());
}

/// The size a preview's box asks for in these tests: not a window's default.
const PREVIEW_BOX: (u16, u16) = (60, 20);

#[test]
fn a_preview_resize_of_a_shown_terminal_applies() {
    let (server, spawner) = TestServer::scripted();
    let (mut b, tb) = attach(&server);
    b.wait_until("first update", |c| c.size_of(tb).is_some());
    let size = b.size_of(tb).expect("first update");
    assert_ne!(size, PREVIEW_BOX, "the test's size is the default");
    let (mut a, _) = attach(&server);
    preview_shown(&mut a, tb);
    resize(&a, tb, PREVIEW_BOX);
    flush(&mut a);
    // An update that follows the resize carries the new size.
    script(&spawner, tb).output(b"after-resize\r\n");
    a.wait_screen(tb, "after-resize");
    b.wait_screen(tb, "after-resize");
    assert_eq!(a.size_of(tb), Some(PREVIEW_BOX), "the preview's size");
    assert_eq!(b.size_of(tb), Some(PREVIEW_BOX), "the window's terminal");
}

#[test]
fn a_preview_resize_of_a_terminal_no_window_shows_applies() {
    let (server, spawner) = TestServer::scripted();
    // `a` attaches first: a window attached after the detach would take the
    // detached workspace and own its terminal.
    let (mut a, _) = attach(&server);
    let (_, t) = detached_workspace(&server);
    preview_shown(&mut a, t);
    let size = a.size_of(t).expect("first update");
    assert_ne!(size, PREVIEW_BOX, "the test's size is the default");
    resize(&a, t, PREVIEW_BOX);
    flush(&mut a);
    script(&spawner, t).output(b"after-resize\r\n");
    a.wait_screen(t, "after-resize");
    assert_eq!(a.size_of(t), Some(PREVIEW_BOX));
}

#[test]
fn an_empty_windows_preview_resize_applies() {
    let (server, spawner) = TestServer::scripted();
    let (mut b, tb) = attach(&server);
    b.wait_until("first update", |c| c.size_of(tb).is_some());
    assert_ne!(
        b.size_of(tb),
        Some(PREVIEW_BOX),
        "the test's size is the default"
    );
    let mut e = attach_with(&server, AttachTo::Overview);
    preview(&e, Some(tb));
    e.wait_until("the preview's first update", |c| c.size_of(tb).is_some());
    resize(&e, tb, PREVIEW_BOX);
    flush(&mut e);
    script(&spawner, tb).output(b"after-resize\r\n");
    e.wait_screen(tb, "after-resize");
    b.wait_screen(tb, "after-resize");
    assert_eq!(e.size_of(tb), Some(PREVIEW_BOX), "the preview's size");
    assert_eq!(b.size_of(tb), Some(PREVIEW_BOX), "the window's terminal");
}

#[test]
fn a_resize_of_a_terminal_not_previewed_is_still_dropped() {
    let (server, spawner) = TestServer::scripted();
    let (mut b, tb) = attach(&server);
    let lines: Vec<u8> = (1..=300)
        .flat_map(|i| format!("{i}\r\n").into_bytes())
        .collect();
    script(&spawner, tb).output(&lines);
    b.wait_until("the last line", |c| has_line(c, tb, "300"));
    let size = b.size_of(tb).expect("first update");
    let (mut a, _) = attach(&server);
    let term = TerminalId::from(tb);
    resize(&a, tb, BIG);
    flush(&mut a);
    // Scrolling stays with the window showing the terminal, preview or not.
    preview_shown(&mut a, tb);
    a.send(&ClientMsg::Scroll { term, delta: 50 });
    flush(&mut a);

    // The window scrolls one line itself: the first offset it sees is its own.
    b.send(&ClientMsg::Scroll { term, delta: 1 });
    let (_, u) = b.wait_update(tb, |u| u.viewport_offset != 0);
    assert_eq!(u.viewport_offset, 1, "the preview scrolled the terminal");
    assert_eq!((u.cols, u.rows), size, "a window not previewing resized");
}

#[test]
fn a_previewed_terminal_stays_visible_when_its_window_looks_away() {
    let (server, spawner) = TestServer::scripted();
    let (mut b, tb) = attach(&server);
    let (mut a, ta) = attach(&server);
    a.send(&ClientMsg::SubscribeOverview { on: true });
    preview(&a, Some(tb));
    a.wait_until("the preview's first update", |c| c.size_of(tb).is_some());
    // `tb` leaves its window's active tab; the preview still shows it.
    b.send(&ClientMsg::NewTab { cwd_from: None });
    b.wait_workspace(|w| w.tabs.len() == 2 && w.active_tab == 1);

    script(&spawner, tb).output(b"seen-42\r\n");
    a.wait_screen(tb, "seen-42");
    // `a`'s own pane is not looked at while its Overview is open (#128), so
    // its output becomes New output at a poll. A poll samples every terminal
    // at once: the one that shows it has sampled `tb`'s output too.
    script(&spawner, ta).output(b"later\r\n");
    a.wait_workspace(|w| status_of(w, ta) == Some(StatusView::NewOutput));
    b.sync();
    let tab0 = |c: &TestClient| c.workspace.as_ref().expect("view").tabs[0].status;
    assert_eq!(
        tab0(&b),
        StatusView::Idle,
        "output in a previewed terminal is seen"
    );

    // Without the preview the same output is new.
    preview(&a, None);
    subscribe_and_sync(&mut a);
    script(&spawner, tb).output(b"unseen-42\r\n");
    b.wait_until("new output", |c| tab0(c) == StatusView::NewOutput);
}

#[test]
fn reveal_raises_the_other_window_with_the_token() {
    let (server, _) = TestServer::scripted();
    let (mut b, tb) = attach_two_tabs(&server);
    let (mut a, _) = attach(&server);
    a.send(&ClientMsg::Reveal {
        term: TerminalId::from(tb),
        activation_token: Some(witty_protocol::WireToken::try_new("tok").expect("a valid token")),
    });
    b.wait_for("Raise", |_, m| matches!(m, ServerMsg::Raise { .. }));
    let ws = b.workspace.as_ref().expect("view");
    assert_eq!(ws.active_tab, 0, "the view came before the Raise");
    assert_eq!(b.raises, [Some("tok".to_owned())]);
    a.sync();
    assert!(a.raises.is_empty(), "the requester is not raised");
}

#[test]
fn reveal_in_own_window_raises_nothing() {
    let (server, _) = TestServer::scripted();
    let (mut a, ta) = attach_two_tabs(&server);
    let (mut b, _) = attach(&server);
    a.send(&ClientMsg::Reveal {
        term: TerminalId::from(ta),
        activation_token: Some(witty_protocol::WireToken::try_new("tok").expect("a valid token")),
    });
    a.wait_workspace(|w| w.active_tab == 0);
    a.sync();
    b.sync();
    assert!(a.raises.is_empty() && b.raises.is_empty());
    assert!(a.opened.is_empty() && a.notices.is_empty());
}

/// A window whose active tab is split into [a, b] with `b` focused, and a
/// second tab after it; returns it, a and b.
fn attach_split_focused_second(server: &TestServer) -> (TestClient, u64, u64) {
    let (mut c, a) = attach(server);
    c.send(&ClientMsg::Split {
        term: TerminalId::from(a),
        dir: SplitDir::Right,
    });
    let ws = c.wait_workspace(|w| w.tabs.first().is_some_and(|t| leaves(t).len() == 2));
    let b = leaves(&ws.tabs[0])
        .into_iter()
        .find(|t| *t != a)
        .expect("the split's new pane");
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2 && w.active_tab == 1);
    let first_tab = c.workspace.as_ref().expect("view").tabs[0].id;
    c.send(&ClientMsg::SelectTab { tab: first_tab });
    c.send(&ClientMsg::Focus {
        term: TerminalId::from(b),
    });
    c.wait_workspace(|w| {
        w.active_tab == 0 && w.tabs[0].focused().expect("terminal tab") == TerminalId::from(b)
    });
    (c, a, b)
}

#[test]
fn raise_workspace_raises_its_window_and_changes_nothing_in_it() {
    let (server, _) = TestServer::scripted();
    let (mut b, _, b2) = attach_split_focused_second(&server);
    let ws_b = ws_of(&b);
    let raise = |token: &str| ClientMsg::RaiseWorkspace {
        workspace: ws_b,
        activation_token: Some(
            witty_protocol::WireToken::try_new(token.to_owned()).expect("a valid token"),
        ),
    };
    let (mut a, _) = attach(&server);
    let unchanged = |c: &TestClient| {
        let ws = c.workspace.as_ref().expect("view");
        (ws.active_tab, ws.tabs[0].focused().expect("terminal tab"))
    };

    // From another window: raised with the token, its tab and focus kept.
    a.send(&raise("tok"));
    b.wait_for("Raise", |_, m| matches!(m, ServerMsg::Raise { .. }));
    assert_eq!(b.raises, [Some("tok".to_owned())]);
    assert_eq!(unchanged(&b), (0, TerminalId::from(b2)), "its focus moved");
    a.sync();
    assert!(a.raises.is_empty(), "the requester is not raised");

    // From a window with no workspace: the same.
    let e = attach_with(&server, AttachTo::Overview);
    e.send(&raise("tok-e"));
    b.wait_until("a second Raise", |c| c.raises.len() == 2);
    assert_eq!(b.raises[1], Some("tok-e".to_owned()));
    assert_eq!(unchanged(&b), (0, TerminalId::from(b2)), "its focus moved");

    // Its own window: nothing.
    b.send(&raise("tok-b"));
    b.sync();
    assert_eq!(b.raises.len(), 2, "{:?}", b.raises);
    assert!(b.opened.is_empty() && b.notices.is_empty());
}

#[test]
fn raise_workspace_of_a_detached_workspace_opens_it_as_reveal_does() {
    let (server, _) = TestServer::scripted();
    // Before the detached one: a plain attach takes a detached workspace.
    let (mut a, _) = attach(&server);
    let (d, _) = detached_workspace(&server);
    a.send(&ClientMsg::RaiseWorkspace {
        workspace: d,
        activation_token: None,
    });
    a.wait_until("OpenWindow", |c| !c.opened.is_empty());
    assert_eq!(a.opened, [d.0]);
}

#[test]
fn reveal_of_a_detached_terminal_asks_the_requester_to_open_it() {
    let (server, _) = TestServer::scripted();
    // Before the detached one: a plain attach takes a detached workspace.
    let (mut a, _) = attach(&server);
    let (d, td) = detached_workspace(&server);
    let reveal = ClientMsg::Reveal {
        term: TerminalId::from(td),
        activation_token: None,
    };
    // Window mode: open a window for it.
    a.send(&reveal);
    a.wait_until("OpenWindow", |c| !c.opened.is_empty());
    assert_eq!(a.opened, [d.0]);

    // Switcher mode: the window switches to it in place.
    set_mode(&a, WindowModeView::Switcher);
    a.send(&reveal);
    a.wait_workspace(|w| w.id == d);
    assert_eq!(a.opened, [d.0]);

    // An empty window attaches it in place.
    a.send(&ClientMsg::Detach);
    a.wait_eof();
    let mut e = attach_with(&server, AttachTo::Overview);
    e.wait_overview(|v| is_detached(v, d));
    e.send(&reveal);
    e.wait_workspace(|w| w.id == d);
    assert!(e.opened.is_empty(), "{:?}", e.opened);

    // The tray is told to open a window.
    e.send(&ClientMsg::Detach);
    e.wait_eof();
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.wait_overview(|v| is_detached(v, d));
    tray.send(&reveal);
    tray.wait_until("OpenWindow", |c| !c.opened.is_empty());
    assert_eq!(tray.opened, [d.0]);
}

#[test]
fn empty_window_attaches_a_chosen_workspace() {
    let (server, spawner) = TestServer::scripted();
    // Before the detached one: a plain attach takes a detached workspace.
    let (a, _) = attach(&server);
    let (d, td) = detached_workspace(&server);

    let mut e = attach_with(&server, AttachTo::Overview);
    e.wait_overview(|v| is_detached(v, d));
    e.send(&ClientMsg::SwitchWorkspace {
        to: AttachTo::Workspace(d),
        launch: None,
    });
    e.wait_workspace(|w| w.id == d);
    // It is a window now: it types into its own terminal.
    type_reaches(&mut e, &spawner, td, "echo attached-$((40+2))\r");

    // Workspaces shown in a window are refused: it stays empty.
    let mut e2 = attach_with(&server, AttachTo::Overview);
    for to in [d, ws_of(&a)] {
        let before = e2.notices.len();
        e2.send(&ClientMsg::SwitchWorkspace {
            to: AttachTo::Workspace(to),
            launch: None,
        });
        e2.wait_until("a Notice", |c| c.notices.len() > before);
    }
    e2.sync();
    assert!(e2.workspace.is_none() && !e2.eof, "still an empty window");

    // A new workspace, with the name the user gave it.
    e2.send(&ClientMsg::SwitchWorkspace {
        to: AttachTo::NewWorkspace {
            cwd_from: None,
            name: Some(witty_protocol::WireName::cut("from the overview")),
        },
        launch: None,
    });
    let ws = e2.wait_workspace(|w| w.tabs.len() == 1);
    assert!(ws.id != d && ws.id != ws_of(&a));
    assert_eq!(ws.name, "from the overview");
}

#[test]
fn an_empty_window_starts_the_program_it_asked_for() {
    let (server, spawner) = TestServer::scripted();
    let mut e = attach_with(&server, AttachTo::Overview);
    let mut spec = witty_protocol::LaunchSpec::default();
    spec.command = common::args(&["htop", "--tree"]);
    e.send(&ClientMsg::SwitchWorkspace {
        to: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        launch: Some(spec),
    });
    let ws = e.wait_workspace(|w| w.tabs.len() == 1);
    let t = active_terms(&ws)[0];
    // The user's shell runs the command, its words last.
    let started = common::spec_of(&spawner, t).shell;
    assert!(
        started.ends_with(&["htop".to_owned(), "--tree".to_owned()]),
        "{started:?}"
    );
    assert_eq!(spawner.specs().len(), 1, "nothing else started");
}

#[test]
fn show_overview_goes_to_the_last_focused_window_or_back() {
    let (server, _) = TestServer::scripted();
    let _keep = detached_workspace(&server);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.send(&ClientMsg::ShowOverview {
        activation_token: Some(witty_protocol::WireToken::try_new("t1").expect("a valid token")),
        request: OverviewRequest::Show,
    });
    tray.wait_until("OpenOverview", |c| !c.open_overviews.is_empty());
    assert_eq!(tray.open_overviews, [OverviewRequest::Show]);

    let (mut a, ta) = attach(&server);
    let (mut b, tb) = attach(&server);
    let looking = |v: &OverviewView| -> Vec<u64> {
        terminals(v)
            .filter(|t| t.looking)
            .map(|t| t.view.id.0)
            .collect()
    };
    a.send(&ClientMsg::WindowFocused { focused: true });
    tray.wait_overview(|v| looking(v) == [ta]);
    a.send(&ClientMsg::WindowFocused { focused: false });
    b.send(&ClientMsg::WindowFocused { focused: true });
    tray.wait_overview(|v| looking(v) == [tb]);

    tray.send(&ClientMsg::ShowOverview {
        activation_token: Some(witty_protocol::WireToken::try_new("tok").expect("a valid token")),
        request: OverviewRequest::ConfirmQuitAll,
    });
    b.wait_until("OverviewRequest", |c| !c.overview_requests.is_empty());
    assert_eq!(b.raises, [Some("tok".to_owned())], "raised first");
    assert_eq!(b.overview_requests, [OverviewRequest::ConfirmQuitAll]);
    tray.sync();
    a.sync();
    assert!(a.raises.is_empty() && a.overview_requests.is_empty());
    assert_eq!(tray.open_overviews.len(), 1);
}

#[test]
fn program_notification_reaches_the_tray() {
    let (server, spawner) = TestServer::scripted();
    let (_a, ta) = attach(&server);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.wait_overview(|v| v.workspaces.len() == 1);
    script(&spawner, ta).output(NOTIFY);
    tray.wait_until("a notification", |c| !c.notifications.is_empty());
    tray.sync();
    assert_eq!(tray.notifications.len(), 1, "{:?}", tray.notifications);
    let n = &tray.notifications[0];
    assert_eq!(n.term.0, ta);
    assert_eq!(n.title.as_deref(), Some("Build"));
    assert_eq!(n.body, "done");
    assert_eq!(n.source, NotifySourceView::Osc777);
}

#[test]
fn program_notification_of_a_detached_terminal_reaches_the_tray() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, ta) = attach(&server);
    let id = ws_of(&a);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    a.send(&ClientMsg::Detach);
    a.wait_eof();
    tray.wait_overview(|v| is_detached(v, id));

    script(&spawner, ta).output(NOTIFY);
    tray.wait_until("a notification", |c| !c.notifications.is_empty());
    let n = &tray.notifications[0];
    assert_eq!(n.term.0, ta);
    assert_eq!(n.title.as_deref(), Some("Build"));
    assert_eq!(n.body, "done");
}

#[test]
fn program_notification_without_a_tray_is_dropped_quietly() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, ta) = attach(&server);
    let id = ws_of(&a);
    let (mut b, _) = attach(&server);
    b.send(&ClientMsg::SubscribeOverview { on: true });
    a.send(&ClientMsg::Detach);
    a.wait_eof();
    b.wait_overview(|v| is_detached(v, id));

    // The title after the notification proves it was handled.
    let s = script(&spawner, ta);
    s.output(NOTIFY);
    s.output(AFTER_NOTIFY);
    b.wait_overview(|v| terminal(v, ta).is_some_and(|t| t.view.title == "after-notify"));
    b.sync();
    assert!(!b.eof && !b.window_closed, "the window stays connected");
    assert!(b.notifications.is_empty(), "{:?}", b.notifications);
    // Nothing was held for a tray that comes later.
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.wait_overview(|v| v.workspaces.len() == 2);
    tray.sync();
    assert!(tray.notifications.is_empty(), "{:?}", tray.notifications);
}

#[test]
fn program_notification_flood_is_capped_for_the_tray() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, ta) = attach(&server);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.wait_overview(|v| v.workspaces.len() == 1);
    let s = script(&spawner, ta);
    for _ in 0..20 {
        s.output(NOTIFY);
    }
    tray.wait_until("ten notifications", |c| c.notifications.len() >= 10);
    tray.sync();
    assert_eq!(tray.notifications.len(), 10);
    // The window that holds the terminal is under the same cap.
    a.sync();
    assert_eq!(a.notifications.len(), 10);
}

#[test]
fn desktop_hint_is_one_notice_and_is_held_without_a_window() {
    let (server, _) = TestServer::scripted();
    let _keep = detached_workspace(&server);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.send(&ClientMsg::DesktopServices {
        tray_host: false,
        notification_service: true,
        hint: Some(witty_protocol::WireText::cut("Install a tray host")),
    });
    let v = tray.wait_overview(|v| v.desktop.checked);
    assert!(!v.desktop.tray_host && v.desktop.notification_service);

    // Held for the next window, then dropped.
    let (mut a, ta) = attach(&server);
    a.wait_until("the hint", |c| !c.notices.is_empty());
    let (mut b, _) = attach(&server);
    b.sync();
    a.sync();
    assert_eq!(a.notices, ["Install a tray host"]);
    assert!(b.notices.is_empty(), "{:?}", b.notices);

    // With a window open, to the most recently focused one.
    a.send(&ClientMsg::WindowFocused { focused: true });
    tray.wait_overview(|v| terminal(v, ta).is_some_and(|t| t.looking));
    tray.send(&ClientMsg::DesktopServices {
        tray_host: false,
        notification_service: false,
        hint: Some(witty_protocol::WireText::cut(
            "Install a notification service",
        )),
    });
    a.wait_until("the second hint", |c| c.notices.len() == 2);
    tray.sync();
    b.sync();
    assert!(b.notices.is_empty(), "{:?}", b.notices);
}

#[test]
fn attention_is_in_the_view() {
    let (server, _) = TestServer::scripted();
    let (mut a, ta) = attach(&server);
    a.send(&ClientMsg::SubscribeOverview { on: true });
    a.send(&ClientMsg::SetAttention {
        term: TerminalId::from(ta),
        attention: AttentionView::Muted,
    });
    a.wait_overview(|v| terminal(v, ta).is_some_and(|t| t.attention == AttentionView::Muted));
    let tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.send(&ClientMsg::SetAttention {
        term: TerminalId::from(ta),
        attention: AttentionView::Watched,
    });
    a.wait_overview(|v| terminal(v, ta).is_some_and(|t| t.attention == AttentionView::Watched));
}

#[test]
fn row_actions_act_by_id() {
    let (server, _) = TestServer::scripted();
    let (mut a, _) = attach(&server);
    for _ in 0..4 {
        a.send(&ClientMsg::NewTab { cwd_from: None });
    }
    let ws = a.wait_workspace(|w| w.tabs.len() == 5);
    let tab = |i: usize| ws.tabs[i].id;

    // From another window.
    let (b, _) = attach(&server);
    b.send(&ClientMsg::RenameTab {
        tab: tab(0),
        title: Some(witty_protocol::WireName::cut("by-b")),
    });
    a.wait_workspace(|w| w.tabs[0].title == "by-b");
    b.send(&ClientMsg::CloseTab { tab: tab(1) });
    a.wait_workspace(|w| w.tabs.len() == 4);

    // From an empty window.
    let mut e = attach_with(&server, AttachTo::Overview);
    e.send(&ClientMsg::RenameTab {
        tab: tab(0),
        title: Some(witty_protocol::WireName::cut("by-e")),
    });
    a.wait_workspace(|w| w.tabs[0].title == "by-e");
    e.send(&ClientMsg::CloseTerminal {
        term: TerminalId::from(leaves(&ws.tabs[2])[0]),
    });
    a.wait_workspace(|w| w.tabs.len() == 3);
    e.send(&ClientMsg::MoveTabToNewWindow { tab: tab(3) });
    e.wait_until("OpenWindow", |c| !c.opened.is_empty());
    a.wait_workspace(|w| w.tabs.len() == 2);

    // Reopening from an empty window shows it there.
    e.wait_until("closed sessions", |c| {
        c.closed.as_ref().is_some_and(|l| l.len() == 2)
    });
    let session = e.closed.as_ref().expect("closed")[0].id;
    e.send(&ClientMsg::ReopenClosed {
        session,
        rerun: false,
        launch: None,
    });
    let reopened = e.wait_workspace(|w| w.tabs.len() == 1);
    assert_ne!(reopened.id, ws.id);
    // From the tray: a window is opened for it.
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.wait_until("closed sessions", |c| {
        c.closed.as_ref().is_some_and(|l| l.len() == 1)
    });
    let session = tray.closed.as_ref().expect("closed")[0].id;
    tray.send(&ClientMsg::ReopenClosed {
        session,
        rerun: false,
        launch: None,
    });
    tray.wait_until("OpenWindow", |c| !c.opened.is_empty());
}

#[test]
fn quit_all_from_an_empty_window_ends_everything() {
    let (mut server, _) = TestServer::scripted();
    let (mut a, _) = attach(&server);
    let mut e = attach_with(&server, AttachTo::Overview);
    e.wait_overview(|v| v.workspaces.len() == 1);
    e.send(&ClientMsg::QuitAll);
    server.wait_exit();
    a.wait_eof();
    assert!(a.window_closed);
    e.wait_eof();
}

#[test]
fn empty_window_can_end_a_workspace() {
    let (server, _) = TestServer::scripted();
    let (_a, _) = attach(&server);
    let (d, _) = detached_workspace(&server);
    let mut e = attach_with(&server, AttachTo::Overview);
    e.wait_overview(|v| is_detached(v, d));
    e.send(&ClientMsg::EndWorkspace { workspace: d });
    e.wait_overview(|v| v.workspaces.iter().all(|w| w.id != d));
    assert!(!e.eof && !e.window_closed, "still an empty window");
}

#[test]
fn end_workspace_from_the_tray_is_ignored() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, ta) = attach(&server);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.send(&ClientMsg::EndWorkspace {
        workspace: ws_of(&a),
    });
    tray.sync();
    type_reaches(&mut a, &spawner, ta, "echo alive-$((40+2))\r");
    assert!(!a.window_closed && !a.eof);
}

#[test]
fn quit_all_from_the_tray_is_ignored() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, ta) = attach(&server);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.send(&ClientMsg::QuitAll);
    tray.sync();
    type_reaches(&mut a, &spawner, ta, "echo alive-$((40+2))\r");
    assert!(!a.window_closed && !a.eof);
}

#[test]
fn mark_all_seen_from_the_tray_is_ignored() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, four) = four_to_clear(&server, &spawner);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.wait_overview(|v| {
        four.iter()
            .all(|t| status_in(v, *t) != Some(StatusView::Idle))
    });
    tray.send(&ClientMsg::MarkAllSeen);
    // A Clear all applies at once: its Overview would come before the `Synced`.
    tray.sync();
    let v = tray.overview.clone().expect("overview");
    for t in four {
        assert_ne!(status_in(&v, t), Some(StatusView::Idle), "{t} cleared");
    }
    type_reaches(&mut a, &spawner, four[0], "echo alive-$((40+2))\r");
}

#[test]
fn detach_from_an_observer_closes_it() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, ta) = attach(&server);
    for to in [AttachTo::Overview, AttachTo::Tray { launch_token: None }] {
        let mut o = attach_with(&server, to);
        o.wait_overview(|v| v.workspaces.len() == 1);
        o.send(&ClientMsg::Detach);
        o.wait_eof();
    }
    type_reaches(&mut a, &spawner, ta, "echo alive-$((40+2))\r");
}

#[test]
fn a_slow_tray_gets_the_notification_before_the_overview_it_caused() {
    const TABS: usize = 32;
    const RENAMES: usize = 50;
    let (server, spawner) = TestServer::scripted();
    let (mut a, ta) = attach(&server);
    for _ in 1..TABS {
        a.send(&ClientMsg::NewTab { cwd_from: None });
    }
    let ws = a.wait_workspace(|w| w.tabs.len() == TABS);
    // Big titles make each Overview large (about 1 KiB a tab).
    let big = |i: usize| format!("{i:03}{}", "\u{1f600}".repeat(253));
    for (i, tab) in ws.tabs.iter().enumerate() {
        a.send(&ClientMsg::RenameTab {
            tab: tab.id,
            title: Some(witty_protocol::WireName::try_new(big(900 + i)).expect("within the cap")),
        });
    }
    let last_setup = big(900 + TABS - 1);
    a.wait_workspace(|w| w.tabs[TABS - 1].title == last_setup);
    a.send(&ClientMsg::SubscribeOverview { on: true });

    // A tray that reads its first Overview, then nothing for a while.
    let stream = server.raw_stream();
    write_msg(&mut &stream, &hello()).expect("hello");
    let attach_msg = ClientMsg::Attach {
        to: AttachTo::Tray { launch_token: None },
        launch: None,
        env: Box::default(),
    };
    write_msg(&mut &stream, &attach_msg).expect("attach");
    set_read_timeout(&stream, Some(LIVENESS)).expect("timeout");
    let mut reader = FrameReader::new(&stream);
    while !matches!(
        reader.read_msg::<ServerMsg>().expect("read").expect("eof"),
        ServerMsg::Overview(_)
    ) {}

    // Far more view bytes than a socket buffer holds: the tray's session is
    // stuck writing, with a later view waiting to be written.
    let tab0 = ws.tabs[0].id;
    for i in 0..RENAMES {
        a.send(&ClientMsg::RenameTab {
            tab: tab0,
            title: Some(witty_protocol::WireName::try_new(big(i)).expect("within the cap")),
        });
    }
    let last = big(RENAMES - 1);
    a.wait_workspace(|w| w.tabs[0].title == last);
    // The notification, then a title: the view showing the title is caused
    // after the notification.
    let s = script(&spawner, ta);
    s.output(NOTIFY);
    s.output(AFTER_NOTIFY);
    a.wait_overview(|v| terminal(v, ta).is_some_and(|t| t.view.title == "after-notify"));

    let mut notified = false;
    loop {
        match reader.read_msg::<ServerMsg>().expect("read").expect("eof") {
            ServerMsg::TerminalNotification(n) => {
                assert_eq!(n.body, "done");
                notified = true;
            }
            ServerMsg::Overview(v)
                if terminal(&v, ta).is_some_and(|t| t.view.title == "after-notify") =>
            {
                assert!(notified, "the Overview came before the notification");
                break;
            }
            _ => {}
        }
    }
}

#[test]
fn a_preview_of_a_terminal_that_ends_is_cleared() {
    let (server, spawner) = TestServer::scripted();
    let (mut b, tb) = attach(&server);
    let (mut a, ta) = attach(&server);
    a.send(&ClientMsg::SubscribeOverview { on: true });
    let updates = |c: &TestClient, t: u64| c.updates.get(&t).copied().unwrap_or(0);

    // Killed (closed by its window), then exited (typed `exit` through the
    // preview).
    let mut ended = vec![tb];
    for how in ["killed", "exited"] {
        b.send(&ClientMsg::NewTab { cwd_from: None });
        let ws = b.wait_workspace(|w| !ended.contains(&active_terms(w)[0]));
        let t = active_terms(&ws)[0];
        ended.push(t);
        preview(&a, Some(t));
        a.wait_until("the preview's first update", |c| c.size_of(t).is_some());
        if how == "killed" {
            b.send(&ClientMsg::CloseTerminal {
                term: TerminalId::from(t),
            });
        } else {
            type_reaches(&mut a, &spawner, t, "exit\r");
            script(&spawner, t).exit(Some(0));
        }
        a.wait_overview(|v| terminal(v, t).is_none());
        let seen = updates(&a, t);
        a.type_str(t, "echo stale-$((40+2))\r");
        subscribe_and_sync(&mut a);
        // `a` streams its own terminal still: an update of `t` due before
        // would arrive before this one.
        print_and_wait(&mut a, &spawner, ta, &format!("{how}-marker"));
        assert_eq!(updates(&a, t), seen, "{how}: the preview still streams");
        assert!(!a.eof && !a.window_closed, "{how}");
    }
    // The preview works again afterwards, and nothing typed above reached
    // a live terminal.
    preview(&a, Some(tb));
    a.type_str(tb, "echo again-$((40+2))\r");
    a.sync();
    let input = written(&spawner, tb);
    assert!(input.contains("echo again-$((40+2))"), "{input:?}");
    script(&spawner, tb).output(b"again-42\r\n");
    a.wait_screen(tb, "again-42");
    assert!(!input.contains("stale-$((40+2))"), "{input:?}");
    let own = written(&spawner, ta);
    assert!(!own.contains("stale-$((40+2))"), "{own:?}");
}

/// A program report that its task is done (OSC 7501).
const DONE: &[u8] = b"\x1b]7501;state=done\x1b\\";

/// Terminal `t`'s status in the Overview.
fn status_in(v: &OverviewView, t: u64) -> Option<StatusView> {
    terminal(v, t).map(|o| o.view.status)
}

/// Gives window `c` a second tab, then makes its first tab's terminal Done
/// and the second tab's terminal New output (output while hidden); returns
/// both, with the first tab active.
fn done_and_new_output(c: &mut TestClient, spawner: &ScriptedSpawner) -> (u64, u64) {
    let done = active_terms(c.workspace.as_ref().expect("view"))[0];
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2 && w.active_tab == 1);
    let new = active_terms(&ws)[0];
    script(spawner, done).output(DONE);
    let first_tab = c.workspace.as_ref().expect("view").tabs[0].id;
    c.send(&ClientMsg::SelectTab { tab: first_tab });
    c.wait_workspace(|w| w.active_tab == 0);
    script(spawner, new).output(b"out-42\r\n");
    c.wait_workspace(|w| {
        status_of(w, done) == Some(StatusView::Done)
            && status_of(w, new) == Some(StatusView::NewOutput)
    });
    (done, new)
}

/// Window `a` with a Done and a New output terminal, and a detached
/// workspace with the same; returns `a` and the four terminals.
fn four_to_clear(server: &TestServer, spawner: &ScriptedSpawner) -> (TestClient, [u64; 4]) {
    // `a` first: a window attaching later would take the detached workspace.
    let (mut a, _) = attach(server);
    let (a1, a2) = done_and_new_output(&mut a, spawner);
    let (mut b, _) = attach(server);
    let (b1, b2) = done_and_new_output(&mut b, spawner);
    b.send(&ClientMsg::Detach);
    b.wait_eof();
    (a, [a1, a2, b1, b2])
}

#[test]
fn mark_all_seen_clears_every_workspace() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, four) = four_to_clear(&server, &spawner);
    a.send(&ClientMsg::SubscribeOverview { on: true });
    a.wait_overview(|v| {
        four.iter()
            .all(|t| status_in(v, *t) != Some(StatusView::Idle))
    });

    a.send(&ClientMsg::MarkAllSeen);
    a.wait_overview(|v| {
        four.iter()
            .all(|t| status_in(v, *t) == Some(StatusView::Idle))
    });
}

#[test]
fn mark_all_seen_from_an_empty_window() {
    let (server, spawner) = TestServer::scripted();
    let (_a, four) = four_to_clear(&server, &spawner);
    let mut e = attach_with(&server, AttachTo::Overview);
    e.wait_overview(|v| {
        four.iter()
            .all(|t| status_in(v, *t) != Some(StatusView::Idle))
    });

    e.send(&ClientMsg::MarkAllSeen);
    e.wait_overview(|v| {
        four.iter()
            .all(|t| status_in(v, *t) == Some(StatusView::Idle))
    });
}

/// A focused window showing two terminals side by side, with its Overview
/// open on the first; returns it and both terminals.
fn split_window_previewing_its_first(server: &TestServer) -> (TestClient, u64, u64) {
    let (mut a, t1) = attach(server);
    a.send(&ClientMsg::Split {
        term: TerminalId::from(t1),
        dir: SplitDir::Right,
    });
    let ws = a.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    let t2 = leaves(&ws.tabs[0])[1];
    a.send(&ClientMsg::WindowFocused { focused: true });
    // Subscribes; its first view comes before the preview.
    subscribe_and_sync(&mut a);
    preview(&a, Some(t1));
    // Waits for the state, not for a count: an Overview published before the
    // preview reached the server would satisfy a barrier on the count (#302).
    a.wait_overview(|v| looking(v) == [t1]);
    (a, t1, t2)
}

#[test]
fn subscribed_window_panes_are_not_looked_at() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, t1, t2) = split_window_previewing_its_first(&server);

    script(&spawner, t2).output(b"behind-42\r\n");
    let v = a.wait_overview(|v| status_in(v, t2) == Some(StatusView::NewOutput));
    assert_eq!(looking(&v), [t1], "only the preview is looked at");
}

#[test]
fn closing_the_overview_restores_looked_at() {
    let (server, _) = TestServer::scripted();
    let (a, t1, t2) = split_window_previewing_its_first(&server);
    let mut tray = attach_with(&server, AttachTo::Tray { launch_token: None });
    tray.wait_overview(|v| looking(v) == [t1]);

    a.send(&ClientMsg::SubscribeOverview { on: false });
    preview(&a, None);
    tray.wait_overview(|v| looking(v) == [t1, t2]);
}

/// A `Sync` id that [`TestClient::sync`] never sends (its ids count up from 1).
const COUNTING_SYNC: u64 = 1 << 40;

/// Reads `c` until a message satisfies `done` (`what`, for a timeout), counting full updates of terminal `t`.
fn full_updates_until(
    c: &mut TestClient,
    t: u64,
    what: &str,
    mut done: impl FnMut(&TestClient, &ServerMsg) -> bool,
) -> usize {
    let mut n = 0;
    c.wait_for(what, |c, m| {
        if matches!(m, ServerMsg::TermUpdate(u) if u.term.0 == t && u.full) {
            n += 1;
        }
        done(c, m)
    });
    n
}

/// Counts the full updates of terminal `t` that reach `c` from now until `c` has synced and then shows `tag`
/// printed in `marker`, a terminal `c`'s window shows. The `Sync` lets the router hand everything `c` sent
/// before to its session; a stream that starts then is pushed before, or with, the print's update.
fn full_updates_through(
    c: &mut TestClient,
    spawner: &ScriptedSpawner,
    t: u64,
    marker: u64,
    tag: &str,
) -> usize {
    c.send(&ClientMsg::Sync { id: COUNTING_SYNC });
    let synced = full_updates_until(
        c,
        t,
        "Synced",
        |_, m| matches!(m, ServerMsg::Synced { id } if *id == COUNTING_SYNC),
    );
    script(spawner, marker).output(tag.as_bytes());
    synced + full_updates_until(c, t, tag, |c, _| c.screen_text(marker).contains(tag))
}

#[test]
fn previewing_an_own_terminal_does_not_restream_it() {
    let (server, spawner) = TestServer::scripted();
    let (_b, tb) = attach(&server);
    let (mut a, t1) = attach(&server);
    a.wait_until("first update", |c| c.size_of(t1).is_some());
    a.send(&ClientMsg::SubscribeOverview { on: true });
    a.sync();

    preview(&a, Some(t1));
    assert_eq!(
        full_updates_through(&mut a, &spawner, t1, t1, "own"),
        0,
        "own terminal re-streamed"
    );
    // The count sees a stream starting: another window's terminal starts with one.
    preview(&a, Some(tb));
    assert_eq!(
        full_updates_through(&mut a, &spawner, tb, t1, "foreign"),
        1,
        "foreign preview"
    );
}

#[test]
fn previewing_an_own_background_terminal_streams_it_until_closed() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, t) = attach_two_tabs(&server);
    let shown = active_terms(a.workspace.as_ref().expect("view"))[0];
    a.wait_until("first update", |c| c.size_of(shown).is_some());
    a.send(&ClientMsg::SubscribeOverview { on: true });
    a.sync();

    // A terminal in the window's own background tab is not on its screen.
    preview(&a, Some(t));
    assert_eq!(
        full_updates_through(&mut a, &spawner, t, shown, "open"),
        1,
        "background preview"
    );

    a.send(&ClientMsg::SubscribeOverview { on: false });
    preview(&a, None);
    // Messages are handled in order: once `a` is synced, the preview has
    // stopped.
    a.sync();
    let seen = a.updates.get(&t).copied().unwrap_or(0);
    // Output in `t`, shown through another preview.
    let mut e = attach_with(&server, AttachTo::Overview);
    preview(&e, Some(t));
    e.wait_until("the preview's first update", |c| c.size_of(t).is_some());
    script(&spawner, t).output(b"after-42\r\n");
    e.wait_screen(t, "after-42");
    // An update of `t` due to `a` would arrive before this one.
    print_and_wait(&mut a, &spawner, shown, "closed");
    assert_eq!(
        a.updates.get(&t).copied().unwrap_or(0),
        seen,
        "the closed preview still streams"
    );
}

#[test]
fn the_overview_fake_meets_the_launcher_contract() {
    let (launches, exits) = crossbeam_channel::unbounded();
    let (buses, bus) = crossbeam_channel::unbounded();
    let (tokens, token) = crossbeam_channel::unbounded();
    let fake = common::FakeLauncher {
        launches,
        buses,
        tokens,
        fail: std::sync::Arc::default(),
    };
    witty_server::testing::helper::fake_launches(&fake, || {
        (
            exits.try_recv().expect("exit reporter"),
            bus.try_recv().expect("session bus"),
            token.try_recv().expect("token"),
        )
    });
    fake.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    witty_server::testing::helper::missing_program(&fake);
}

struct HelperServer {
    server: TestServer,
    launches: crossbeam_channel::Receiver<HelperExit>,
    /// The session bus address of each launch, in order.
    buses: crossbeam_channel::Receiver<Option<String>>,
    /// The token of each launch, in order.
    tokens: crossbeam_channel::Receiver<WireToken>,
    fail: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl HelperServer {
    fn start() -> Self {
        let (tx, launches) = crossbeam_channel::unbounded();
        let (bus_tx, buses) = crossbeam_channel::unbounded();
        let (token_tx, tokens) = crossbeam_channel::unbounded();
        let fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fake = common::FakeLauncher {
            launches: tx,
            buses: bus_tx,
            tokens: token_tx,
            fail: fail.clone(),
        };
        let (server, _) = TestServer::scripted_with(|c| {
            c.helper = Some(std::sync::Arc::new(fake));
        });
        Self {
            server,
            launches,
            buses,
            tokens,
            fail,
        }
    }

    /// As [`Self::start`], with settings that follow the returned sender.
    fn start_live() -> (Self, crossbeam_channel::Sender<LiveSettings>) {
        Self::start_live_from(false)
    }

    /// As [`Self::start_live`], with the file wanting a helper at start as `wanted`.
    fn start_live_from(wanted: bool) -> (Self, crossbeam_channel::Sender<LiveSettings>) {
        let (tx, launches) = crossbeam_channel::unbounded();
        let (bus_tx, buses) = crossbeam_channel::unbounded();
        let (token_tx, tokens) = crossbeam_channel::unbounded();
        let fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let fake = common::FakeLauncher {
            launches: tx,
            buses: bus_tx,
            tokens: token_tx,
            fail: fail.clone(),
        };
        let (server, live) = scripted_live(|c| {
            c.helper = Some(std::sync::Arc::new(fake));
            c.settings.helper_wanted = wanted;
        });
        (
            Self {
                server,
                launches,
                buses,
                tokens,
                fail,
            },
            live,
        )
    }

    /// The next launch, within [`LIVENESS`].
    fn launched(&self, why: &str) -> HelperExit {
        self.launches
            .recv_timeout(LIVENESS)
            .unwrap_or_else(|_| panic!("not launched: {why}"))
    }

    /// The session bus address the next launch not yet read was given, within [`LIVENESS`].
    fn bus_of_launch(&self) -> Option<String> {
        self.buses
            .recv_timeout(LIVENESS)
            .expect("a launch's address")
    }

    /// The server's own helper of the next launch whose token is not yet read, attached as the tray: it sends that
    /// launch's token.
    fn own_tray(&self) -> TestClient {
        let token = self
            .tokens
            .recv_timeout(LIVENESS)
            .expect("a launch's token");
        attach_with(
            &self.server,
            AttachTo::Tray {
                launch_token: Some(token),
            },
        )
    }

    /// No launch once each of `after` is synced: the router has handled everything they sent, and what reached
    /// it before (a helper's end, a reload).
    fn quiet(&self, after: &mut [&mut TestClient], why: &str) {
        for c in after.iter_mut() {
            c.sync();
        }
        assert!(self.launches.try_recv().is_err(), "launched: {why}");
    }
}

/// A server on scripted terminals whose settings follow the returned sender, configured by `tweak` first. The
/// channel is a rendezvous: `send` returns once the router has taken the value, so what a test sends afterwards
/// is handled under it.
fn scripted_live(
    tweak: impl FnOnce(&mut ServerConfig),
) -> (TestServer, crossbeam_channel::Sender<LiveSettings>) {
    let (tx, rx) = crossbeam_channel::bounded(0);
    let (server, _) = TestServer::scripted_with(|c| {
        tweak(c);
        c.live = rx;
    });
    (server, tx)
}

fn crashed() -> HelperEnd {
    HelperEnd::Failed {
        how: "signal: 11 (SIGSEGV)".into(),
    }
}

#[test]
fn a_running_helper_is_started_once() {
    // The first window starts it; while it runs, neither an empty window,
    // the tray connecting nor a second window starts another. That
    // observers alone never launch is the Helper unit tests' job.
    let h = HelperServer::start();
    let (_w1, _) = attach(&h.server);
    let _running = h.launched("the first real window starts it");
    let mut empty = attach_with(&h.server, AttachTo::Overview);
    let mut tray = h.own_tray();
    let (mut w2, _) = attach(&h.server);
    h.quiet(&mut [&mut empty, &mut tray, &mut w2], "one is running");
}

/// A window with a workspace that sends `bus` as its session bus address.
fn attach_on_bus(server: &TestServer, bus: Option<&str>) -> TestClient {
    let mut env = ClientEnv::default();
    env.session_bus = bus.map(|b| WireText::try_new(b).expect("within the cap"));
    let mut c = server.connect_with(ClientOptions {
        env,
        ..ClientOptions::default()
    });
    c.wait_workspace(|w| !w.tabs.is_empty());
    c
}

#[test]
fn a_windows_session_bus_reaches_the_helper_launch() {
    let h = HelperServer::start();
    let _w = attach_on_bus(&h.server, Some("unix:path=/run/user/1000/bus"));
    let exit = h.launched("the window starts it");
    assert_eq!(
        h.bus_of_launch().as_deref(),
        Some("unix:path=/run/user/1000/bus")
    );
    // A second window on another bus does not restart it; the next launch uses the latest address, and a window
    // that sends none leaves it.
    let mut w2 = attach_on_bus(&h.server, Some("unix:path=/run/user/1001/bus"));
    let mut w3 = attach_on_bus(&h.server, None);
    h.quiet(&mut [&mut w2, &mut w3], "one is running");
    exit.ended(crashed());
    let _again = h.launched("restarted after the crash");
    assert_eq!(
        h.bus_of_launch().as_deref(),
        Some("unix:path=/run/user/1001/bus")
    );
}

#[test]
fn a_helper_that_crashes_before_connecting_is_restarted() {
    let h = HelperServer::start();
    let (_w, _) = attach(&h.server);
    h.launched("first").ended(crashed());
    let _again = h.launched("restarted after the crash");
}

#[test]
fn a_connected_helper_that_crashes_is_restarted() {
    let h = HelperServer::start();
    let (_w, _) = attach(&h.server);
    let exit = h.launched("first");
    let mut tray = h.own_tray();
    tray.wait_overview(|_| true);
    tray.disconnect();
    exit.ended(crashed());
    let _again = h.launched("restarted after the crash");
}

/// Tabs a stuck reader's workspace view grows by, and renames that fill its
/// queue, in the overflow tests.
const TABS: usize = 32;
const RENAMES: usize = 50;

/// A server with a fake helper launcher and a small bytes budget for a
/// client's queue, and the receiver of its launches' exit reporters. The
/// budget is above what a window that reads legitimately queues (an
/// `Activity` message for each of its terminals, 64 bytes each, when its
/// session lags) and below four of the notifications [`notify_then_title`]
/// prints, so only a connection that reads nothing crosses it. (A message
/// budget of two is crossed by a window that is merely slow.) A window that
/// reads is still not safe from it when it asks for many tabs at once: each
/// new tab queues a counted `Show` of about 150 bytes, and a session thread
/// starved by a loaded machine leaves 31 tabs' worth over the budget (#652).
/// So the tests add tabs one at a time, each waiting for the view that shows
/// it. A tab's `Show` is queued right after its view, and the next tab's view
/// is queued only once that view was written, so it comes after that `Show`:
/// at most one tab's `Show`s wait.
fn overflow_server() -> (
    TestServer,
    std::sync::Arc<ScriptedSpawner>,
    crossbeam_channel::Receiver<HelperExit>,
    crossbeam_channel::Receiver<WireToken>,
) {
    let (tx, launches) = crossbeam_channel::unbounded();
    let (token_tx, tokens) = crossbeam_channel::unbounded();
    let fake = common::FakeLauncher {
        launches: tx,
        buses: crossbeam_channel::unbounded().0,
        tokens: token_tx,
        fail: std::sync::Arc::default(),
    };
    let (server, spawner) = TestServer::scripted_with(|c| {
        c.helper = Some(std::sync::Arc::new(fake));
        c.queue_budget.bytes = 8192;
    });
    (server, spawner, launches, tokens)
}

/// A title big enough that a few views fill a socket buffer.
fn big_title(i: usize) -> String {
    format!("{i:03}{}", "\u{1f600}".repeat(253))
}

/// Eight program notifications with the longest body (about 2 KB each, the
/// most the server keeps; ten a terminal are allowed in ten seconds), then a
/// title change that follows them.
fn notify_then_title() -> Vec<u8> {
    let notify = format!("\x1b]777;notify;Build;{}\x07", "x".repeat(3000));
    let mut out = notify.repeat(8).into_bytes();
    out.extend_from_slice(AFTER_NOTIFY);
    out
}

/// A raw connection that has said hello and attached to `to`, with a read
/// timeout: the test reads what it wants and then reads nothing, so the
/// server's session for it gets stuck writing.
fn raw_attach(server: &TestServer, to: AttachTo) -> witty_platform::Stream {
    let stream = server.raw_stream();
    common::send_hello(&stream);
    write_msg(
        &mut &stream,
        &ClientMsg::Attach {
            to,
            launch: None,
            env: Box::default(),
        },
    )
    .expect("attach");
    set_read_timeout(&stream, Some(LIVENESS)).expect("timeout");
    stream
}

/// The tray test has several waits that otherwise fail with the same
/// "workspace view" timeout (#729). Inspect the mirror only on failure.
enum TrayWait<'a> {
    Attach,
    Tabs(usize),
    /// The last title of the tab at this index.
    Renamed(usize, &'a str),
}

impl TrayWait<'_> {
    fn wait(self, client: &mut TestClient) -> WorkspaceView {
        use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

        // Keep the usual deadline and message processing. The client is
        // never reused after a panic, only read before resuming the unwind.
        let result = catch_unwind(AssertUnwindSafe(|| {
            client.wait_workspace(|w| match self {
                Self::Attach => !w.tabs.is_empty(),
                Self::Tabs(n) => w.tabs.len() == n,
                Self::Renamed(index, last) => w.tabs[index].title == last,
            })
        }));
        result.unwrap_or_else(|panic| {
            self.report(client);
            resume_unwind(panic)
        })
    }

    fn report(&self, client: &TestClient) {
        let tabs = client.workspace.as_ref().map_or(&[][..], |w| &w.tabs[..]);
        let seen = tabs.len();
        match self {
            Self::Attach => eprintln!("tray overflow attachment, observed {seen} tabs"),
            Self::Tabs(n) => eprintln!("tray overflow expected {n} tabs, observed {seen}"),
            Self::Renamed(index, last) => {
                let stale: Vec<_> = tabs
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.title != *last)
                    .take(TABS)
                    .map(|(index, t)| (index, t.id.0))
                    .collect();
                eprintln!(
                    "tray overflow renames of tab {index}, observed {seen} tabs, stale (index, id) {stale:?}"
                );
            }
        }
        for notice in client.notices.iter().rev().take(3) {
            let brief: String = notice.chars().take(160).collect();
            eprintln!("recent notice {brief:?}");
        }
    }
}

#[test]
fn an_overflowing_tray_reaches_the_helper() {
    let (server, spawner, launches, tokens) = overflow_server();
    let mut a = server.connect();
    let ta = active_terms(&TrayWait::Attach.wait(&mut a))[0];
    let exit = launches.recv_timeout(LIVENESS).expect("first launch");
    let token = tokens.recv_timeout(LIVENESS).expect("its token");
    // One tab at a time (see `overflow_server`).
    let mut ws = TrayWait::Tabs(1).wait(&mut a);
    for n in 2..=TABS {
        a.send(&ClientMsg::NewTab { cwd_from: None });
        ws = TrayWait::Tabs(n).wait(&mut a);
    }

    // The helper's own tray, that reads its first Overview, then nothing: big
    // Overviews leave its session stuck writing.
    let stream = raw_attach(
        &server,
        AttachTo::Tray {
            launch_token: Some(token),
        },
    );
    let mut reader = FrameReader::new(&stream);
    while !matches!(
        reader.read_msg::<ServerMsg>().expect("read").expect("eof"),
        ServerMsg::Overview(_)
    ) {}
    // Every tab, so that the views fill the tray's socket buffer however
    // much of them the server coalesces.
    for tab in &ws.tabs {
        for i in 0..RENAMES {
            a.send(&ClientMsg::RenameTab {
                tab: tab.id,
                title: Some(
                    witty_protocol::WireName::try_new(big_title(i)).expect("within the cap"),
                ),
            });
        }
    }
    let last = big_title(RENAMES - 1);
    // Tab by tab: the burst is seconds of work, which a loaded machine stretches past one wait's limit (#729).
    for index in 0..TABS {
        TrayWait::Renamed(index, &last).wait(&mut a);
    }

    // The terminal notifies once its window has gone, with no window to take
    // them: only the tray's queue fills.
    a.send(&ClientMsg::Detach);
    a.wait_eof();
    let mut e = attach_with(&server, AttachTo::Overview);
    e.wait_overview(|_| true);
    script(&spawner, ta).output(&notify_then_title());
    e.wait_overview(|v| terminal(v, ta).is_some_and(|t| t.view.title == "after-notify"));

    // The router handled the notifications before the title, so it has
    // dropped the tray by now.
    exit.ended(HelperEnd::Exited);
    let _again = launches
        .recv_timeout(LIVENESS)
        .expect("started again after the drop");
}

#[test]
fn an_overflowing_window_starts_no_helper() {
    let (server, spawner, launches, _tokens) = overflow_server();
    // A window that reads up to a workspace of many tabs, then nothing:
    // big workspace views leave its session stuck writing.
    let stream = raw_attach(&server, AttachTo::Default);
    let mut reader = FrameReader::new(&stream);
    let mut view = |want: usize| loop {
        match reader.read_msg::<ServerMsg>().expect("read").expect("eof") {
            ServerMsg::Workspace(ws) if ws.tabs.len() >= want => break ws,
            _ => {}
        }
    };
    let first = view(1);
    let ta = leaves(&first.tabs[0])[0];
    let exit = launches.recv_timeout(LIVENESS).expect("first launch");
    // One tab at a time (see `overflow_server`).
    let mut ws = first;
    for n in 2..=TABS {
        write_msg(&mut &stream, &ClientMsg::NewTab { cwd_from: None }).expect("tab");
        ws = view(n);
    }
    for tab in &ws.tabs {
        for i in 0..RENAMES {
            let rename = ClientMsg::RenameTab {
                tab: tab.id,
                title: Some(
                    witty_protocol::WireName::try_new(big_title(i)).expect("within the cap"),
                ),
            };
            write_msg(&mut &stream, &rename).expect("rename");
        }
    }
    // The window now reads nothing; the Overview shows once the router has
    // handled every rename. Its terminal notifies, which counts against its
    // queue; a window that watches the Overview sees the title that follows,
    // so the router has dropped the window by then.
    let last = big_title(RENAMES - 1);
    let mut e = attach_with(&server, AttachTo::Overview);
    // Tab by tab, as in `an_overflowing_tray_reaches_the_helper`.
    for tab in &ws.tabs {
        e.wait_overview(|v| {
            v.workspaces
                .iter()
                .flat_map(|w| w.tabs.iter())
                .any(|t| t.id == tab.id && t.title == last)
        });
    }
    script(&spawner, ta).output(&notify_then_title());
    e.wait_overview(|v| terminal(v, ta).is_some_and(|t| t.view.title == "after-notify"));

    // A window is not the tray: the helper ending cleanly is not a restart.
    exit.ended(HelperEnd::Exited);
    e.sync();
    assert!(
        launches.try_recv().is_err(),
        "started again for a window that was dropped"
    );
}

#[test]
fn a_launch_that_failed_is_retried_by_the_next_window() {
    let h = HelperServer::start();
    h.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let (mut w1, _) = attach(&h.server);
    h.quiet(&mut [&mut w1], "the launch failed");
    h.fail.store(false, std::sync::atomic::Ordering::SeqCst);
    let (_w2, _) = attach(&h.server);
    let _now = h.launched("the next window retries");
}

#[test]
fn helper_goodbye_is_not_restarted() {
    let h = HelperServer::start();
    let (mut w, _) = attach(&h.server);
    let exit = h.launched("first");
    let mut tray = h.own_tray();
    tray.wait_overview(|_| true);
    tray.send(&ClientMsg::Detach);
    tray.wait_eof();
    drop(tray);
    exit.ended(HelperEnd::Exited);
    h.quiet(&mut [&mut w], "said goodbye");
    let (mut w2, _) = attach(&h.server);
    h.quiet(&mut [&mut w2], "said goodbye, even for a new window");
}

/// What the test server starts with, and `helper_wanted` as given.
fn live(helper_wanted: bool) -> LiveSettings {
    LiveSettings {
        helper_wanted,
        ..ServerConfig::for_tests().settings
    }
}

#[test]
fn tray_off_then_on_restarts_the_helper_once() {
    let (h, settings) = HelperServer::start_live();
    let (mut w, _) = attach(&h.server);
    let exit = h.launched("first");
    let mut tray = h.own_tray();
    tray.wait_overview(|_| true);
    tray.send(&ClientMsg::Detach);
    tray.wait_eof();
    drop(tray);
    exit.ended(HelperEnd::Exited);
    h.quiet(&mut [&mut w], "said goodbye");
    settings.send(live(false)).expect("the router takes it");
    h.quiet(&mut [&mut w], "off launches nothing");
    settings.send(live(true)).expect("the router takes it");
    let _again = h.launched("the file turned it back on");
    settings.send(live(true)).expect("the router takes it");
    h.quiet(&mut [&mut w], "a second true with no goodbye in between");
}

#[test]
fn witty_tray_0_wins() {
    // No launcher is configured (`WITTY_TRAY=0`): nothing launches, and the server goes on.
    let (server, settings) = scripted_live(|_| {});
    let (_w, _) = attach(&server);
    settings.send(live(true)).expect("the router takes it");
    let (_w2, _) = attach(&server);
}

#[test]
fn reloads_that_leave_it_on_do_not_restart_the_helper() {
    let (h, settings) = HelperServer::start_live_from(true);
    let (mut w, _) = attach(&h.server);
    let exit = h.launched("first");
    let mut tray = h.own_tray();
    tray.wait_overview(|_| true);
    tray.send(&ClientMsg::Detach);
    tray.wait_eof();
    drop(tray);
    exit.ended(HelperEnd::Exited);
    for scrollback in [500, 600] {
        let mut s = live(true);
        s.emulator.scrollback = scrollback;
        settings.send(s).expect("the router takes it");
    }
    h.quiet(
        &mut [&mut w],
        "an unrelated change is not the file turning it on",
    );
}

#[test]
fn a_toggle_with_no_window_open_waits_for_the_next_window() {
    let (h, settings) = HelperServer::start_live();
    let (mut w, _) = attach(&h.server);
    let exit = h.launched("first");
    let mut tray = h.own_tray();
    tray.wait_overview(|_| true);
    tray.send(&ClientMsg::Detach);
    tray.wait_eof();
    drop(tray);
    exit.ended(HelperEnd::Exited);
    // The workspace stays; no window shows it.
    w.send(&ClientMsg::Detach);
    w.wait_eof();
    settings.send(live(false)).expect("the router takes it");
    settings.send(live(true)).expect("the router takes it");
    // An empty window that names no session bus changes nothing for the helper.
    let mut e = attach_with(&h.server, AttachTo::Overview);
    h.quiet(&mut [&mut e], "no window is open");
    let (_w2, _) = attach(&h.server);
    let _now = h.launched("the next window starts it");
}

#[test]
fn the_last_measured_resize_owns_pixel_reports_even_when_only_dpi_changes() {
    let (server, spawner) = TestServer::scripted();
    let (mut owner, t) = attach(&server);
    let program = script(&spawner, t);
    let reports = || {
        program.output(b"\x1b[14t\x1b[5n\x1b[16t");
        program.take_replies()
    };
    assert_eq!(reports(), b"\x1b[0n");
    let resize_with = |window: &mut TestClient, cell_px| {
        window.send(&ClientMsg::Resize {
            term: TerminalId::from(t),
            cols: 80,
            rows: 24,
            cell_px,
        });
        flush(window);
    };
    resize_with(&mut owner, Some((9, 18)));
    assert_eq!(reports(), b"\x1b[4;432;720t\x1b[0n\x1b[6;18;9t");
    let (mut other, _) = attach(&server);
    preview_shown(&mut other, t);
    resize_with(&mut other, None);
    assert_eq!(reports(), b"\x1b[4;432;720t\x1b[0n\x1b[6;18;9t");
    resize_with(&mut other, Some((11, 22)));
    assert_eq!(reports(), b"\x1b[4;528;880t\x1b[0n\x1b[6;22;11t");
    resize_with(&mut owner, Some((12, 23)));
    other.send(&ClientMsg::Detach);
    other.wait_eof();
    owner.send(&ClientMsg::Detach);
    owner.wait_eof();
    assert_eq!(reports(), b"\x1b[4;552;960t\x1b[0n\x1b[6;23;12t");
}

#[test]
fn image_reaches_preview_and_reattach_without_a_second_reply() {
    let (server, spawner) = TestServer::scripted();
    let (mut owner, t) = attach(&server);
    let program = script(&spawner, t);
    let wait_for_image = |window: &mut TestClient| {
        window.wait_for("the red pixel", |_, m| {
            let ServerMsg::TermUpdate(update) = m else {
                return false;
            };
            if update.term.0 != t {
                return false;
            }
            let Some(snapshot) = &update.images else {
                return false;
            };
            let Some(source) = snapshot.sources.first() else {
                return false;
            };
            assert_eq!(source.data.as_ref(), [255, 0, 0]);
            assert_eq!(snapshot.placements[0].source, source.id);
            true
        });
    };
    program.output(b"\x1b_Ga=T,i=32,p=2,t=d,f=24,s=1,v=1,c=1,r=1,C=1;/wAA\x1b\\");
    wait_for_image(&mut owner);
    assert_eq!(program.take_replies(), b"\x1b_Gi=32,p=2;OK\x1b\\");
    let mut view = attach_with(&server, AttachTo::Overview);
    preview(&view, Some(t));
    wait_for_image(&mut view);
    view.send(&ClientMsg::Detach);
    view.wait_eof();
    owner.send(&ClientMsg::Detach);
    owner.wait_eof();
    let mut attached = server.connect();
    wait_for_image(&mut attached);
    program.output(b"\x1b[5n");
    assert_eq!(program.take_replies(), b"\x1b[0n");
}

#[test]
fn progress_survives_detach_and_clears_in_both_views() {
    use witty_protocol::ProgressView;
    let (server, spawner) = TestServer::scripted();
    let (mut observer, _) = attach(&server);
    let (_, t) = detached_workspace(&server);
    observer.send(&ClientMsg::SubscribeOverview { on: true });
    let source = script(&spawner, t);
    source.output(b"\x1b]7501;state=working:progress=73\x07");
    let current = Some(ProgressView::Running(Some(73)));
    observer.wait_overview(|v| terminal(v, t).is_some_and(|o| o.view.progress == current));
    let (mut owner, rejoined) = attach(&server);
    assert_eq!(rejoined, t);
    assert_eq!(
        owner.workspace.as_ref().expect("attached").terminals[0].progress,
        current
    );
    owner.send(&ClientMsg::MarkSeen { term: t.into() });
    owner.sync();
    assert_eq!(
        owner.workspace.as_ref().expect("attached").terminals[0].progress,
        current
    );
    source.output(b"\x1b]7501;state=clear\x07");
    owner.wait_workspace(|w| w.terminals[0].progress.is_none());
    observer.wait_overview(|v| terminal(v, t).is_some_and(|o| o.view.progress.is_none()));
}
