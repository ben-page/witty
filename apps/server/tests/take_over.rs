//! An upgrade between two servers of this build, through the keeper (ADR-0037): `jetty-server --take-over` (the
//! starter a newer window runs) has the keeper start a server that takes over from the running one, and says how
//! it went in its exit code and one line on stdout: 0 took over, 75 another upgrade is in progress, 1 it did not
//! happen. A `--take-over` server with nothing to take over from starts as a plain server.
//!
//! Sandboxed (see `support`): the keeper and the servers can never reach the user's own. What an upgrade keeps (a
//! busy shell, a full-screen program, the windows' workspaces) and an aborted upgrade at each stage are in
//! `upgrade.rs`; both use the harness in `support::upgrade`.
#![allow(clippy::expect_used)]

mod support;

use jetty_protocol::ServerMsg;
use support::upgrade::{
    Cleanup, LIVENESS, Window, cmdline, keeper, logs, old_server, server_at, server_log, starter,
    stdout,
};
use support::{Stray, keeper_log, require_keeper, runtime_dir};

/// A `--take-over` server with nothing to take over from (no server runs, as when the keeper restarts a crashed
/// server that was started with `--take-over`) starts as a plain server: the starter is told the upgrade did not
/// happen, and the server serves on.
#[test]
fn a_take_over_with_nothing_to_take_over_from_starts_a_plain_server() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let out = starter(tmp.path(), &runtime, &[]);
    let keeper = keeper(tmp.path());
    // After the keeper's handle, so it drops first, while the keeper still runs.
    let _cleanup = Cleanup(tmp.path().to_path_buf());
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
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (old_pid, old, window) = old_server(tmp.path(), &runtime);
    let keeper = keeper(tmp.path());
    // After the keeper's handle, so it drops first, while the keeper still runs.
    let _cleanup = Cleanup(tmp.path().to_path_buf());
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
    let window = Window::attach(&runtime);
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
