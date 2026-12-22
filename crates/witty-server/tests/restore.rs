//! Saved workspace layouts (ADR-0034): kept through a restart, a crash and a detach, cleared by Quit and End
//! Everything, restored as detached workspaces with fresh shells, and held commands run only when asked. On
//! scripted terminals whose servers keep their stores in a state dir, as a real server does.

#![allow(clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use common::{
    LIVENESS, PROGRAM, TestClient, TestServer, attach, attach_with, canonical_tempdir, cwd_of,
    leaves, script, type_reaches, written,
};
use witty_core::{LayoutStore, SavedLayout};
use witty_persist::JsonLayoutStore;
use witty_protocol::{AttachTo, ClientMsg, SplitDir, TerminalId};
use witty_pty::testing::ScriptedSpawner;

/// Polls the layouts file in `state` until `pred` holds (the save is debounced on the persist thread).
fn wait_layouts(state: &Path, what: &str, pred: impl Fn(&SavedLayout) -> bool) -> SavedLayout {
    let store = JsonLayoutStore::new(state);
    let deadline = Instant::now() + LIVENESS;
    loop {
        if let Ok(l) = store.load()
            && pred(&l)
        {
            return l;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn terminals(l: &SavedLayout) -> usize {
    l.workspaces
        .iter()
        .flat_map(|w| &w.tabs)
        .map(|t| t.terminals().len())
        .sum()
}

#[test]
fn a_restart_restores_the_split_layout_detached_with_fresh_shells() {
    let state = tempfile::tempdir().expect("state dir");
    let (mut server, spawner, shutdown) = TestServer::scripted_in_with_shutdown(state.path());
    let (mut c, t) = attach(&server);
    let (_d, dir) = canonical_tempdir();
    // The shell reports no folder: the server reads it from the OS.
    script(&spawner, t).set_cwd(Some(dir.clone()));
    let name = dir.rsplit('/').next().expect("folder name").to_owned();
    c.wait_workspace(|w| w.tabs[0].title == name);
    c.send(&ClientMsg::Split {
        term: TerminalId::from(t),
        dir: SplitDir::Right,
    });
    c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);

    shutdown.send(()).expect("signal shutdown");
    c.wait_eof();
    server.wait_exit();
    let saved = JsonLayoutStore::new(state.path()).load().expect("load");
    assert_eq!(terminals(&saved), 2, "{saved:?}");

    let (restarted, spawner) = TestServer::scripted_in(state.path(), |_| {});
    let mut c = restarted.connect();
    // A plain attach takes the most recently detached workspace: the restored one.
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.tabs.len(), 1);
    let panes = leaves(&ws.tabs[0]);
    assert_eq!(panes.len(), 2, "the split came back");
    assert!(
        ws.terminals.iter().all(|v| v.held_command.is_none()),
        "plain shells hold nothing"
    );
    // A fresh shell, started in the saved folder.
    assert_eq!(cwd_of(&spawner, panes[0]).as_deref(), Some(dir.as_str()));
    c.wait_until("Recently closed", |c| c.closed.is_some());
    assert_eq!(
        c.closed.as_ref().map(Vec::len),
        Some(0),
        "a restart records nothing in Recently closed"
    );
}

#[test]
fn quit_and_end_everything_clears_the_saved_layouts() {
    let state = tempfile::tempdir().expect("state dir");
    let (mut server, _spawner) = TestServer::scripted_in(state.path(), |_| {});
    let (mut c, t) = attach(&server);
    c.send(&ClientMsg::Split {
        term: TerminalId::from(t),
        dir: SplitDir::Down,
    });
    c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    wait_layouts(state.path(), "the split saved", |l| terminals(l) == 2);

    c.send(&ClientMsg::QuitAll);
    c.wait_eof();
    server.wait_exit();
    let saved = JsonLayoutStore::new(state.path()).load().expect("load");
    assert_eq!(saved, SavedLayout::default());

    let (restarted, _spawner) = TestServer::scripted_in(state.path(), |_| {});
    let mut c = restarted.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(
        leaves(&ws.tabs[0]).len(),
        1,
        "a new workspace, nothing restored"
    );
}

#[test]
fn closing_a_window_keeps_its_layout_saved() {
    let state = tempfile::tempdir().expect("state dir");
    let (server, _spawner) = TestServer::scripted_in(state.path(), |_| {});
    let (mut c, t) = attach(&server);
    c.send(&ClientMsg::Split {
        term: TerminalId::from(t),
        dir: SplitDir::Right,
    });
    c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    c.send(&ClientMsg::Detach);
    c.wait_eof();
    let l = wait_layouts(state.path(), "the detached split saved", |l| {
        terminals(l) == 2
    });
    assert_eq!(l.workspaces.len(), 1);
}

/// After a downgrade, `layouts.json` is a newer build's: this one keeps its own layouts through a restart, and leaves
/// that file as it is.
#[test]
fn an_older_build_keeps_its_layouts_beside_a_newer_file() {
    let state = tempfile::tempdir().expect("state dir");
    let newer = r#"{"version":7,"generation":3,"workspaces":[],"windows":[]}"#;
    let file = state.path().join("layouts.json");
    std::fs::write(&file, newer).expect("write");

    let (mut server, _spawner, shutdown) = TestServer::scripted_in_with_shutdown(state.path());
    let (mut c, _t) = attach(&server);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2);
    shutdown.send(()).expect("signal shutdown");
    c.wait_eof();
    server.wait_exit();

    let (restarted, _spawner) = TestServer::scripted_in(state.path(), |_| {});
    let mut c = restarted.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.tabs.len(), 2, "both tabs came back");
    assert_eq!(std::fs::read_to_string(&file).expect("read"), newer);
}

/// An older build that nobody used saves nothing: an empty layout saved later than the newer build's file would win
/// over it.
#[test]
fn an_older_build_stopped_unused_leaves_only_the_newer_file() {
    let state = tempfile::tempdir().expect("state dir");
    let newer = r#"{"version":7,"generation":3,"workspaces":[],"windows":[]}"#;
    let file = state.path().join("layouts.json");
    std::fs::write(&file, newer).expect("write");

    let (mut server, _spawner, shutdown) = TestServer::scripted_in_with_shutdown(state.path());
    shutdown.send(()).expect("signal shutdown");
    server.wait_exit();

    assert_eq!(std::fs::read_to_string(&file).expect("read"), newer);
    let layouts: Vec<_> = std::fs::read_dir(state.path())
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name())
        .filter(|n| n.to_string_lossy().starts_with("layouts."))
        .collect();
    assert_eq!(layouts, ["layouts.json"]);
}

/// What a crash leaves: the layouts file of a server that never ended. One terminal's shell was running a
/// command; nothing ran it again.
fn crashed_layout(dir: &str) -> String {
    format!(
        r#"{{"version":1,"workspaces":[{{"name":"crashed","tabs":[{{"tree":{{"split":{{"dir":"right","ratio":0.3,
            "a":{{"leaf":{{"cwd":"{dir}","title":"a","running":"echo held-$((40+2))"}}}},
            "b":{{"leaf":{{"cwd":"{dir}","title":"b"}}}}}}}}}}]}}]}}"#
    )
}

#[test]
fn after_a_crash_a_held_command_runs_only_when_asked() {
    let state = tempfile::tempdir().expect("state dir");
    let (_d, dir) = canonical_tempdir();
    std::fs::write(state.path().join("layouts.json"), crashed_layout(&dir)).expect("write");
    let (server, spawner) = TestServer::scripted_in(state.path(), |_| {});
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let panes = leaves(&ws.tabs[0]);
    assert_eq!(panes.len(), 2);
    let held = |ws: &witty_protocol::WorkspaceView, t: u64| {
        ws.terminals
            .iter()
            .find(|v| v.id.0 == t)
            .and_then(|v| v.held_command.clone())
    };
    assert_eq!(held(&ws, panes[0]).as_deref(), Some("echo held-$((40+2))"));
    assert_eq!(held(&ws, panes[1]), None);

    // Not run on its own: the shell gets a later command, and nothing before it.
    type_reaches(&mut c, &spawner, panes[0], "echo shell-$((1+1))\n");

    c.send(&ClientMsg::AnswerHeld {
        term: TerminalId::from(panes[0]),
        run: true,
    });
    let ws = c.wait_workspace(|w| w.terminals.iter().all(|v| v.held_command.is_none()));
    let typed = written(&spawner, panes[0]);
    assert!(typed.contains("echo held-$((40+2))"), "{typed:?}");
    assert_eq!(leaves(&ws.tabs[0]), panes);
    wait_layouts(state.path(), "the answered command no longer saved", |l| {
        l.workspaces
            .iter()
            .flat_map(|w| &w.tabs)
            .all(|t| t.terminals().iter().all(|s| s.held.is_none()))
            && terminals(l) == 2
    });
}

#[test]
fn a_dismissed_held_command_is_dropped_unrun() {
    let state = tempfile::tempdir().expect("state dir");
    let (_d, dir) = canonical_tempdir();
    std::fs::write(state.path().join("layouts.json"), crashed_layout(&dir)).expect("write");
    let (server, spawner) = TestServer::scripted_in(state.path(), |_| {});
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let t = leaves(&ws.tabs[0])[0];
    c.send(&ClientMsg::AnswerHeld {
        term: TerminalId::from(t),
        run: false,
    });
    c.wait_workspace(|w| w.terminals.iter().all(|v| v.held_command.is_none()));
    // The shell gets a later command, and nothing before it.
    type_reaches(&mut c, &spawner, t, "echo shell-$((1+1))\n");
}

#[test]
fn restored_workspaces_wait_detached_in_the_overview() {
    let state = tempfile::tempdir().expect("state dir");
    let (_d, dir) = canonical_tempdir();
    std::fs::write(state.path().join("layouts.json"), crashed_layout(&dir)).expect("write");
    let (server, _spawner) = TestServer::scripted_in(state.path(), |_| {});
    let mut o = attach_with(&server, AttachTo::Overview);
    o.send(&ClientMsg::SubscribeOverview { on: true });
    let view = o.wait_overview(|v| v.workspaces.iter().any(|w| w.name == "crashed"));
    let ws = view
        .workspaces
        .iter()
        .find(|w| w.name == "crashed")
        .expect("restored");
    assert!(ws.detached_at_unix.is_some(), "detached");
    let terms: usize = ws.tabs.iter().map(|t| t.terminals.len()).sum();
    assert_eq!(terms, 2);
}

#[test]
fn a_held_command_waits_while_a_program_runs() {
    let state = tempfile::tempdir().expect("state dir");
    let (_d, dir) = canonical_tempdir();
    std::fs::write(state.path().join("layouts.json"), crashed_layout(&dir)).expect("write");
    let (server, spawner) = TestServer::scripted_in(state.path(), |_| {});
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let t = leaves(&ws.tabs[0])[0];
    script(&spawner, t).set_foreground(Some(PROGRAM));
    c.wait_until("the terminal busy", |c| c.busy.get(&t) == Some(&true));
    c.send(&ClientMsg::AnswerHeld {
        term: TerminalId::from(t),
        run: true,
    });
    c.sync();
    assert!(
        c.notices.iter().any(|n| n.contains("held command waits")),
        "{:?}",
        c.notices
    );
    let ws = c.wait_workspace(|_| true);
    assert!(
        ws.terminals
            .iter()
            .any(|v| v.id.0 == t && v.held_command.is_some()),
        "still held"
    );
}

/// What [`unsampled_window`] sets up: the server and the Overview client are kept alive for the test.
struct Unsampled {
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    _server: TestServer,
    _overview: TestClient,
    window: TestClient,
    spawner: Arc<ScriptedSpawner>,
    held: u64,
}

/// A server whose busy poll never samples, with a client in the Overview that started no terminal and saw the
/// restored workspace `crashed`; then a window attached to that workspace. Returns the window, the spawner and the
/// terminal holding the command, before `AnswerHeld`.
fn unsampled_window(foreground: Option<u32>) -> Unsampled {
    let state = tempfile::tempdir().expect("state dir");
    let (d, dir) = canonical_tempdir();
    std::fs::write(state.path().join("layouts.json"), crashed_layout(&dir)).expect("write");
    let (server, spawner) = TestServer::scripted_in(state.path(), |cfg| {
        cfg.intervals.busy_poll = Duration::from_secs(3600);
    });
    let mut o = attach_with(&server, AttachTo::Overview);
    o.send(&ClientMsg::SubscribeOverview { on: true });
    o.wait_overview(|v| v.workspaces.iter().any(|w| w.name == "crashed"));
    let specs = spawner.specs();
    assert_eq!(specs.len(), 2, "the Overview started no terminal");
    if foreground.is_some() {
        for (id, _) in &specs {
            spawner
                .terminal(*id)
                .expect("a scripted terminal")
                .set_foreground(foreground);
        }
    }
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| !w.tabs.is_empty());
    let t = leaves(&ws.tabs[0])[0];
    Unsampled {
        _dirs: (state, d),
        _server: server,
        _overview: o,
        window: c,
        spawner,
        held: t,
    }
}

#[test]
fn a_held_command_waits_for_a_program_the_first_poll_has_not_seen() {
    let mut u = unsampled_window(Some(PROGRAM));
    let (c, spawner, t) = (&mut u.window, &u.spawner, u.held);
    // The attach's poll asks the terminal now, as the answer must.
    c.wait_until("the terminal busy", |c| c.busy.get(&t) == Some(&true));
    c.send(&ClientMsg::AnswerHeld {
        term: TerminalId::from(t),
        run: true,
    });
    c.sync();
    assert!(
        c.notices.iter().any(|n| n.contains("held command waits")),
        "{:?}",
        c.notices
    );
    let ws = c.wait_workspace(|_| true);
    assert!(
        ws.terminals
            .iter()
            .any(|v| v.id.0 == t && v.held_command.is_some()),
        "still held"
    );
    let typed = written(spawner, t);
    assert!(!typed.contains("echo held-"), "{typed:?}");
}

#[test]
fn a_held_command_runs_at_once_when_the_shell_owns_the_foreground_before_the_first_poll() {
    let mut u = unsampled_window(None);
    let (c, spawner, t) = (&mut u.window, &u.spawner, u.held);
    c.send(&ClientMsg::AnswerHeld {
        term: TerminalId::from(t),
        run: true,
    });
    c.sync();
    assert!(
        !c.notices.iter().any(|n| n.contains("held command waits")),
        "{:?}",
        c.notices
    );
    let ws = c.wait_workspace(|w| {
        w.terminals
            .iter()
            .any(|v| v.id.0 == t && v.held_command.is_none())
    });
    assert!(
        ws.terminals
            .iter()
            .all(|v| v.id.0 != t || v.held_command.is_none()),
        "the held command is gone"
    );
    let typed = written(spawner, t);
    assert!(typed.contains("echo held-$((40+2))"), "{typed:?}");
}

#[test]
fn detached_git_only_layout_survives_idle_exit_and_restores_no_shell() {
    use witty_protocol::{GitOpen, GitPageView, TabContentView, WirePath};
    let state = tempfile::tempdir().expect("state");
    let (mut server, spawner) = TestServer::scripted_in(state.path(), |_| {});
    let (mut client, shell) = attach(&server);
    let workspace = client.workspace.as_ref().expect("shown").id;
    client.send(&ClientMsg::OpenGit {
        workspace,
        target: GitOpen::Folder(WirePath::new("/no-longer-here").expect("fits")),
        another: false,
    });
    let git = client.wait_workspace(|w| w.tabs.len() == 2).tabs[1].id;
    client.send(&ClientMsg::GitPage {
        tab: git,
        page: GitPageView::History,
    });
    script(&spawner, shell).exit(Some(0));
    client.wait_workspace(|w| {
        w.terminals.is_empty()
            && matches!(
                w.tabs[0].content,
                TabContentView::Git {
                    page: GitPageView::History,
                    ..
                }
            )
    });
    client.send(&ClientMsg::Detach);
    client.wait_eof();
    server.wait_exit();
    let saved = JsonLayoutStore::new(state.path())
        .load()
        .expect("final layout");
    assert_eq!(terminals(&saved), 0);
    assert_eq!(saved.workspaces.len(), 1);
    let (server, _) = TestServer::scripted_in(state.path(), |_| {});
    let mut c = server.connect();
    let restored = c.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(restored.tabs.len(), 1);
    assert_eq!(restored.terminals.len(), 0);
    assert_eq!(restored.tabs[0].id, git);
    assert_eq!(
        restored.tabs[0].content,
        TabContentView::Git {
            folder: WirePath::new("/no-longer-here"),
            source: None,
            page: GitPageView::History
        }
    );
}

/// The desktop entry starts a normal server with no window. A missing
/// layout or an unreadable one must leave no program or listener behind.
#[test]
fn login_without_a_valid_layout_exits_without_starting_a_shell() {
    for invalid in [false, true] {
        let state = tempfile::tempdir().expect("state");
        if invalid {
            std::fs::write(state.path().join("layouts.json"), b"{broken").expect("bad layout");
        }
        let (mut server, spawner) = TestServer::scripted_in(state.path(), |config| {
            config.exit_waits.no_client = Duration::ZERO;
        });
        server.wait_exit();
        assert!(spawner.specs().is_empty());
        assert!(!server.sock.exists());
    }
}
