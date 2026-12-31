//! An upgrade between two servers of this build, through the keeper (ADR-0037): `witty-server --take-over` (the
//! starter a newer window runs) has the keeper start a server that takes over from the running one, and says how
//! it went in its exit code and one line on stdout: 0 took over, 75 another upgrade is in progress, 1 it did not
//! happen. A `--take-over` server with nothing to take over from starts as a plain server.
//!
//! Sandboxed (see `support`): the keeper and the servers can never reach the user's own. What an upgrade keeps (a
//! busy shell, a full-screen program, the windows' workspaces) and an aborted upgrade at each stage are in
//! `upgrade.rs`; both use the harness in `support::upgrade`.
#![allow(clippy::expect_used)]

mod support;

use std::path::Path;

use support::upgrade::window::Window;
use support::upgrade::{
    Cleanup, LIVENESS, cmdline, logs, old_server, server_at, server_log, starter, stdout,
};
use support::{Stray, keeper_log, require_client, require_keeper, runtime_dir};
use witty_agents::{Caller, ControlClient, ControlReply, ControlRequest};
use witty_core::{AdapterId, ConsentState, MessagingAnswer, MessagingStore};
use witty_persist::JsonMessagingStore;
use witty_protocol::ServerMsg;

/// A `--take-over` server with nothing to take over from (no server runs, as when the keeper restarts a crashed
/// server that was started with `--take-over`) starts as a plain server: the starter is told the upgrade did not
/// happen, and the server serves on.
#[test]
fn a_take_over_with_nothing_to_take_over_from_starts_a_plain_server() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let mut sandbox = Cleanup::new(tmp.path());
    let out = starter(tmp.path(), &runtime, &[]);
    let keeper = sandbox.keeper();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}{}",
        stdout(&out),
        logs(tmp.path())
    );
    assert!(
        stdout(&out).contains("no running server"),
        "{}",
        stdout(&out)
    );
    let (pid, server) = server_at(&runtime, None);
    assert!(cmdline(pid).contains("--take-over"), "{}", cmdline(pid));
    assert!(
        server_log(tmp.path()).contains("nothing to take over from; starting as a plain server"),
        "{}",
        logs(tmp.path())
    );
    let _window = Window::attach(&runtime);
    assert!(server.stop(LIVENESS), "the server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// An upgrade between two servers of this build: the new server takes the old one's terminal over, the old one's
/// window is told to relaunch, the old server exits, and the new one serves on the socket.
#[test]
fn an_upgrade_takes_the_old_servers_terminal_over() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut sandbox, old_pid, old, window) = old_server(tmp.path(), &runtime);
    let keeper = sandbox.keeper();
    let term = window.first;
    let shell_pid = window.shell_pid("before");
    let shell = Stray::open(shell_pid, "sh").expect("the tab's shell runs");

    let out = starter(tmp.path(), &runtime, &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        stdout(&out),
        logs(tmp.path())
    );
    assert!(
        stdout(&out).contains("took over 1 terminal"),
        "{}",
        stdout(&out)
    );
    window.wait("Relaunch", |m| matches!(m, ServerMsg::Relaunch { .. }));
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );
    let (new_pid, new) = server_at(&runtime, Some(old_pid));
    assert!(
        cmdline(new_pid).contains("--take-over"),
        "{}",
        cmdline(new_pid)
    );
    // The same terminal, running the same program: not a fresh shell under its id.
    let window = Window::return_to(&runtime, &window);
    assert_eq!(window.first, term, "the terminal kept its id");
    assert!(!shell.has_exited(), "the shell ended in the upgrade");
    assert_eq!(
        window.shell_pid("after"),
        shell_pid,
        "the new server's terminal runs the shell from before the upgrade"
    );
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// The code of the server's refusal when a process that is no agent's lists the agents as `adapter` in terminal
/// `terminal`.
fn refused(runtime: &Path, adapter: &str, terminal: u64) -> String {
    let hooks = runtime.join("witty").join("hooks.sock");
    let control = witty_agents::control_socket_beside(&hooks);
    let mut c = ControlClient::connect(&control, LIVENESS).expect("the control socket");
    let caller = Caller {
        adapter: adapter.to_owned(),
        terminal: Some(terminal),
        thread: None,
    };
    c.send(&ControlRequest::List { caller }).expect("send");
    match c.recv().expect("a reply") {
        ControlReply::Error { code, .. } => code,
        other => panic!("not refused: {other:?}"),
    }
}

/// Agents can call the server from its start on, and its successor after an upgrade: only those the user allowed to
/// exchange messages, and only from their own terminal.
#[test]
fn the_control_socket_is_served_before_and_after_an_upgrade() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let state = tmp.path().join("state").join("witty");
    std::fs::create_dir_all(&state).expect("the state folder");
    let claude = AdapterId::new("claude-code").expect("adapter id");
    JsonMessagingStore::new(&state)
        .save(&[MessagingAnswer {
            adapter: claude,
            state: ConsentState::Added,
            since: None,
            reloaded: false,
            users_rules: Vec::new(),
        }])
        .expect("the user's answer");
    let (mut sandbox, old_pid, _old, window) = old_server(tmp.path(), &runtime);
    let keeper = sandbox.keeper();
    let shell = window.first.0;
    assert_eq!(refused(&runtime, "claude-code", shell), "not_seen");
    assert_eq!(refused(&runtime, "claude-code", 99), "not_the_agent");
    assert_eq!(refused(&runtime, "codex", shell), "kind_off");

    let out = starter(tmp.path(), &runtime, &[]);
    let done = stdout(&out);
    assert_eq!(out.status.code(), Some(0), "{done}{}", logs(tmp.path()));
    let (_, new) = server_at(&runtime, Some(old_pid));
    assert_eq!(refused(&runtime, "claude-code", shell), "not_seen");
    assert_eq!(refused(&runtime, "codex", shell), "kind_off");
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// A starter without a state folder still prints exactly one line, which says so, and exits 1: its state folder
/// cannot be made (a file stands where its parent should be), so it starts nothing and asks no keeper.
#[test]
fn a_starter_without_a_state_folder_prints_one_line() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let blocked = tmp.path().join("not-a-folder");
    std::fs::write(&blocked, "").expect("a file where the state folder's parent goes");
    let out = support::server_command(tmp.path(), &runtime)
        .arg("--take-over")
        .env("XDG_STATE_HOME", &blocked)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .expect("run the starter");
    let printed = stdout(&out);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{printed}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(printed.lines().count(), 1, "{printed:?}");
    assert!(printed.ends_with('\n'), "{printed:?}");
    assert!(printed.starts_with("no state folder: "), "{printed:?}");
    assert!(
        !runtime.join("witty").join("keeper.sock").exists(),
        "a keeper was started"
    );
}
