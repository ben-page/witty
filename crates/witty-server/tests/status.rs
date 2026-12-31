//! Terminal status end to end: program reports (OSC 7501), the capability
//! reply, program notifications to the owning window (with the flood
//! guard), command marks and `MarkSeen`. On scripted terminals, but for the
//! capability reply, which a real program reads back through its PTY. When a
//! program's exit is seen is a router unit test (`router/status.rs`,
//! `program_exit_drops_working`).

#![allow(clippy::expect_used)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]
mod common;

use std::time::Duration;

use common::{LIVENESS, PROGRAM, TestClient, TestServer, attach, leaves, script, shell_server};
use witty_protocol::{
    AttentionView, ClientMsg, LaunchPlace, LaunchSpec, NotifySourceView, ServerMsg, StatusView,
    TerminalId, WorkspaceId, WorkspaceTarget,
};
use witty_pty::testing::ScriptedSpawner;

/// A program's `OSC 7501` report with `fields`.
fn osc7501(fields: &str) -> Vec<u8> {
    format!("\x1b]7501;{fields}\x1b\\").into_bytes()
}

/// A program notification titled "T" with the body "B".
const NOTIFY: &[u8] = b"\x1b]777;notify;T;B\x07";

#[test]
fn osc7501_blocked_reaches_tab_status() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    script(&spawner, t).output(&osc7501("state=blocked:app=demo"));
    let ws = c.wait_workspace(|w| w.tabs[0].status == StatusView::NeedsYou);
    assert_eq!(ws.terminals[0].id.0, t);
    assert_eq!(ws.terminals[0].status, StatusView::NeedsYou);
    assert_eq!(ws.terminals[0].status_msg, None);
}

#[test]
fn needs_you_count_reaches_every_window() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, t) = attach(&server);
    script(&spawner, t).output(&osc7501("state=blocked:app=demo"));
    a.wait_for("NeedsYou 1", |_, m| {
        matches!(m, ServerMsg::NeedsYou { count: 1 })
    });
    // A window that attaches later is told at once.
    let mut b = server.connect();
    b.wait_until("NeedsYou 1 on attach", |c| c.needs_you == Some(1));
    // The program clears its report (typing does not: only a bell's or a
    // notification's Needs you ends on input), and every window is told.
    script(&spawner, t).output(&osc7501("state=clear:app=demo"));
    a.wait_until("NeedsYou 0", |c| c.needs_you == Some(0));
    b.wait_until("NeedsYou 0", |c| c.needs_you == Some(0));
}

/// Two windows on two terminals that both report Needs you: window `a`
/// (with both tabs), a second window `b`, and the second tab's terminal and
/// id. Both have been told the count is 2.
fn two_needing_you(
    server: &TestServer,
    spawner: &ScriptedSpawner,
) -> (TestClient, TestClient, u64, witty_protocol::TabId) {
    let (mut a, t1) = attach(server);
    a.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = a.wait_workspace(|w| w.tabs.len() == 2);
    let second = ws.tabs[1].clone();
    let t2 = leaves(&second)[0];
    for t in [t1, t2] {
        script(spawner, t).output(&osc7501("state=blocked:app=demo"));
    }
    a.wait_until("NeedsYou 2", |c| c.needs_you == Some(2));
    let mut b = server.connect();
    b.wait_until("NeedsYou 2 on attach", |c| c.needs_you == Some(2));
    (a, b, t2, second.id)
}

#[test]
fn muting_a_needs_you_terminal_updates_every_windows_count() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, mut b, t2, _) = two_needing_you(&server, &spawner);
    let set = |attention| ClientMsg::SetAttention {
        term: TerminalId::from(t2),
        attention,
    };
    b.send(&set(AttentionView::Muted));
    a.wait_until("NeedsYou 1", |c| c.needs_you == Some(1));
    b.wait_until("NeedsYou 1", |c| c.needs_you == Some(1));
    b.send(&set(AttentionView::Watched));
    a.wait_until("NeedsYou 2 again", |c| c.needs_you == Some(2));
    b.wait_until("NeedsYou 2 again", |c| c.needs_you == Some(2));
}

#[test]
fn closing_a_needs_you_terminal_updates_every_windows_count() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, mut b, _, tab) = two_needing_you(&server, &spawner);
    b.send(&ClientMsg::CloseTab { tab });
    a.wait_until("NeedsYou 1", |c| c.needs_you == Some(1));
    b.wait_until("NeedsYou 1", |c| c.needs_you == Some(1));
}

/// How many terminals `c`'s last workspace list says need the user in `ws`; `None` when it does not list `ws`.
fn listed(c: &TestClient, ws: WorkspaceId) -> Option<u32> {
    let list = c.workspaces.as_ref()?;
    list.iter().find(|w| w.id == ws).map(|w| w.needs_you)
}

#[test]
fn each_workspace_lists_how_many_of_its_terminals_need_you() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, t) = attach(&server);
    let asking = a.wait_workspace(|_| true).id;
    let mut b = server.connect();
    let quiet = b.wait_workspace(|_| true).id;
    assert_ne!(asking, quiet);
    script(&spawner, t).output(&osc7501("state=blocked:app=demo"));
    for c in [&mut a, &mut b] {
        c.wait_until("the asking workspace alone", |c| {
            (listed(c, asking), listed(c, quiet)) == (Some(1), Some(0))
        });
    }
    // Muting leaves the count, as it leaves the total.
    let set = |attention| ClientMsg::SetAttention {
        term: TerminalId::from(t),
        attention,
    };
    b.send(&set(AttentionView::Muted));
    b.wait_until("muted", |c| listed(c, asking) == Some(0));
    b.send(&set(AttentionView::Watched));
    b.wait_until("watched", |c| listed(c, asking) == Some(1));
    // A window that attaches later is told at once.
    let mut late = server.connect();
    late.wait_until("on attach", |c| listed(c, asking) == Some(1));
    script(&spawner, t).output(&osc7501("state=clear:app=demo"));
    b.wait_until("cleared", |c| listed(c, asking) == Some(0));
}

#[test]
fn a_moved_tab_takes_its_needs_you_to_its_new_workspace() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, mut b, _, tab) = two_needing_you(&server, &spawner);
    let from = a.wait_workspace(|_| true).id;
    let to = b.wait_workspace(|_| true).id;
    a.wait_until("both in one", |c| listed(c, from) == Some(2));
    a.send(&ClientMsg::MoveTabToWorkspace {
        tab,
        to: WorkspaceTarget::Existing(to),
    });
    for c in [&mut a, &mut b] {
        c.wait_until("one in each", |c| {
            (listed(c, from), listed(c, to)) == (Some(1), Some(1))
        });
    }
}

/// Has the shell in `t` send `OSC <query> ST` and print the reply it reads back, up to its final `\`.
///
/// Echo goes off before the query is sent: a reply that arrives before `read -s` turns it off is echoed ahead of the
/// printed value, which then wraps at the edge of the screen. `read` waits as long as the test does.
fn query_in_band(c: &mut TestClient, t: u64, query: &str) {
    let wait = LIVENESS.as_secs();
    c.type_str(
        t,
        &format!(
            "stty -echo; printf '\\033]{query}\\033\\\\'; read -rs -t {wait} -d '\\\\' r; printf '%q\\n' \"$r\"\r"
        ),
    );
}

#[test]
fn capability_query_is_answered_in_band() {
    let (_scripts, _home, server) = shell_server("bash", &[], |c| {
        c.settings.shell = vec!["bash".into(), "--norc".into()];
    });
    let (mut c, t) = attach(&server);
    query_in_band(&mut c, t, "7501;?");
    // bash read the reply (up to its final `\`) from its own terminal.
    c.wait_screen(t, r"$'\E]7501;?\E'");
}

/// The scripted notifications have reached the router before each `sync`
/// (the router reads terminal events from the inbox a `Sync` goes through),
/// so the counts after it are final.
#[test]
fn program_notification_reaches_its_window_once_per_event() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, t) = attach(&server);
    let (mut b, _) = attach(&server);
    script(&spawner, t).output(&NOTIFY.repeat(2));
    a.sync();
    assert_eq!(a.notifications.len(), 2, "{:?}", a.notifications);
    for n in &a.notifications {
        assert_eq!(n.term.0, t);
        assert_eq!(n.source, NotifySourceView::Osc777);
        assert_eq!(n.title.as_deref(), Some("T"));
        assert_eq!(n.body, "B");
    }

    // A burst of 20 from another terminal: 10 reach the window.
    a.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = a.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&ws.tabs[1])[0];
    script(&spawner, t2).output(&NOTIFY.repeat(20));
    a.sync();
    let from_t2 = |c: &TestClient| c.notifications.iter().filter(|n| n.term.0 == t2).count();
    assert_eq!(from_t2(&a), 10);

    b.sync();
    assert!(b.notifications.is_empty(), "{:?}", b.notifications);
}

/// The marks are printed as a shell's integration prints them around a
/// command that runs a program for longer than `long_running`.
#[test]
fn long_command_marks_reach_working_then_done() {
    let (server, spawner) =
        TestServer::scripted_with(|c| c.settings.status.long_running = Duration::from_secs(1));
    let (mut c, t) = attach(&server);
    let s = script(&spawner, t);
    s.output(b"\x1b]133;C\x1b\\");
    s.set_foreground(Some(PROGRAM));
    c.wait_workspace(|w| w.tabs[0].status == StatusView::Working);
    s.output(b"\x1b]133;D;0\x1b\\\x1b]133;A\x1b\\");
    let ws = c.wait_workspace(|w| w.tabs[0].status == StatusView::Done);
    assert_eq!(ws.terminals[0].status, StatusView::Done);
}

#[test]
fn mark_seen_clears_done_for_owner_only() {
    let (server, spawner) = TestServer::scripted();
    let (mut a, t) = attach(&server);
    script(&spawner, t).output(&osc7501("state=done"));
    a.wait_workspace(|w| w.tabs[0].status == StatusView::Done);

    // Another window (its own connection) cannot mark `t` seen.
    let (mut b, _) = attach(&server);
    b.send(&ClientMsg::MarkSeen {
        term: TerminalId::from(t),
    });
    // Once b's `Sync` is answered its MarkSeen was handled, and a view it
    // changed was queued for a before a's own `Synced`.
    b.sync();
    a.sync();
    let ws = a.workspace.clone().expect("workspace");
    assert_eq!(ws.tabs[0].status, StatusView::Done);
    assert!(
        !b.workspace
            .expect("b's workspace")
            .terminals
            .iter()
            .any(|v| v.id.0 == t)
    );

    a.send(&ClientMsg::MarkSeen {
        term: TerminalId::from(t),
    });
    let ws = a.wait_workspace(|w| w.tabs[0].status == StatusView::Idle);
    assert_eq!(ws.terminals[0].status, StatusView::Idle);
}

/// A profile's command starts through the login shell, which `exec`s it,
/// so its foreground pid is the shell's for life (a script's foreground is
/// its shell's pid until set); it still counts as a program in the
/// foreground, and its bell in a hidden tab raises Needs you.
#[test]
fn profile_command_bell_in_hidden_tab_needs_you() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, _) = attach(&server);
    let mut spec = LaunchSpec::default();
    // Never run (the terminal is scripted): a command only makes the launch a
    // command's terminal (`mark_command`), whose shell pid is not the shell's.
    spec.command = common::args(&["sh", "-c", r#"printf "\a"; sleep 5"#]);
    c.send(&ClientMsg::Launch {
        spec,
        place: LaunchPlace::NewTab,
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let launched = leaves(&ws.tabs[1])[0];
    // The Overview's busy flag is the status poll's look at the foreground:
    // once it is set, the status has seen a program there.
    common::subscribe_and_sync(&mut c);
    c.wait_overview(|v| {
        v.workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .flat_map(|t| &t.terminals)
            .any(|o| o.view.id.0 == launched && o.busy)
    });
    let first_tab = ws.tabs[0].id;
    c.send(&ClientMsg::SelectTab { tab: first_tab });
    c.wait_workspace(|w| w.active_tab == 0);
    script(&spawner, launched).output(b"\x07");
    let ws = c.wait_workspace(|w| {
        w.tabs.len() == 2 && w.active_tab == 0 && w.tabs[1].status == StatusView::NeedsYou
    });
    assert_eq!(ws.tabs[0].status, StatusView::Idle);
}

#[test]
fn osc99_support_is_answered_on_the_requesting_pty() {
    let (_scripts, _home, server) = shell_server("bash", &[], |c| {
        c.settings.shell = vec!["bash".into(), "--norc".into()];
    });
    let (mut c, t) = attach(&server);
    query_in_band(&mut c, t, "99;i=abc:p=?;");
    c.wait_screen(t, r"$'\E]99;i=abc:p=?;p=title,body:o=always:u=0,1,2\E'");
}

#[test]
fn terminal_progress_reaches_the_window_without_overwriting_attention() {
    use witty_protocol::ProgressView::{Error, Paused, Running};
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    let s = script(&spawner, t);
    for (osc, progress) in [
        ("9;4;1;0", Some(Running(Some(0)))),
        ("9;4;3", Some(Running(None))),
        ("9;4;4;40", Some(Paused(Some(40)))),
        ("9;4;2;55", Some(Error(Some(55)))),
        ("9;4;1;100", Some(Running(Some(100)))),
        ("9;4;0", None),
    ] {
        s.output(format!("\x1b]{osc}\x07").as_bytes());
        c.wait_workspace(|w| w.terminals[0].progress == progress);
    }
    s.output(&osc7501("state=blocked:progress=73"));
    let w = c.wait_workspace(|w| w.terminals[0].progress == Some(Running(Some(73))));
    assert_eq!(w.tabs[0].status, StatusView::NeedsYou);
    s.output(&osc7501("state=blocked:progress=74"));
    c.wait_workspace(|w| w.terminals[0].progress == Some(Running(Some(74))));
    s.output(b"\x1bc");
    c.wait_workspace(|w| w.terminals[0].progress.is_none());
}
