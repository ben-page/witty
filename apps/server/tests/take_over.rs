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

use witty_protocol::ServerMsg;
use support::upgrade::window::Window;
use support::upgrade::{
    Cleanup, LIVENESS, cmdline, logs, old_server, server_at, server_log, starter, stdout,
};
use support::{Stray, keeper_log, require_client, require_keeper, runtime_dir};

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
