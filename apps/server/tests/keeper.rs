//! A server started the usual way (no `--foreground`) runs as the keeper's child (ADR-0037, #372): `jetty-server`
//! asks the keeper to start it, starting the keeper first when none runs.
//!
//! Sandboxed (see `support`): the keeper and the server can never reach the user's own. The test stops the server
//! it caused and checks that the keeper then exits by itself; anything still running at a panic is killed.
#![allow(clippy::expect_used)]

mod support;

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use jetty_platform::{connect_at, peer_pid};
use support::{
    Stray, keeper_log, keeper_pid, require_keeper, runtime_dir, server_command, server_command_at,
};

/// How long each step waits.
const LIVENESS: Duration = Duration::from_secs(12);

/// Process `pid`'s parent, from `/proc/<pid>/stat` (its fourth field, after the parenthesised name, which may
/// itself hold spaces or parentheses).
fn parent_of(pid: u32) -> u32 {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("read stat");
    let (_, rest) = stat.rsplit_once(')').expect("stat has a name");
    rest.split_whitespace()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .expect("stat has a parent")
}

#[test]
fn the_server_is_the_keepers_child() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let out = server_command(tmp.path(), &runtime)
        .stderr(Stdio::piped())
        .output()
        .expect("run jetty-server");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{said}{}",
        out.status,
        keeper_log(tmp.path())
    );

    let sock = runtime.join("jetty").join("server.sock");
    let stream = connect_at(&sock).expect("the server answers");
    let server_pid = peer_pid(&stream).expect("the server's pid");
    drop(stream);
    let server = Stray::open(server_pid, "jetty-server").expect("the server runs");
    let keeper_pid = keeper_pid(tmp.path());
    let keeper = keeper_pid.and_then(|pid| Stray::open(pid, "jetty-keeper"));
    assert_eq!(
        Some(parent_of(server_pid)),
        keeper_pid,
        "the server's parent is not the keeper; {}",
        keeper_log(tmp.path())
    );

    // Neither pins the folder `jetty-server` was started in (this test's) for its whole life.
    for (pid, what) in [(server_pid, "server")]
        .into_iter()
        .chain(keeper_pid.map(|p| (p, "keeper")))
    {
        assert_eq!(
            std::fs::read_link(format!("/proc/{pid}/cwd")).expect("read cwd"),
            Path::new("/"),
            "the {what}'s folder"
        );
    }

    // The server holds no terminal: once it stops, the keeper has nothing left and exits, removing its socket.
    assert!(server.stop(LIVENESS), "the server kept running");
    let keeper = keeper.expect("the keeper runs");
    assert!(
        keeper.exits_within(LIVENESS),
        "the keeper kept running after its last server; {}",
        keeper_log(tmp.path())
    );
    assert!(
        !runtime.join("jetty").join("keeper.sock").exists(),
        "keeper.sock is left"
    );
}

#[test]
fn a_missing_keeper_falls_back_to_a_plain_start() {
    // A copy of the server alone in a folder, with nothing else on `PATH`: no keeper to be found.
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).expect("bin dir");
    let server_exe = bin.join("jetty-server");
    std::fs::copy(env!("CARGO_BIN_EXE_jetty-server"), &server_exe).expect("copy jetty-server");
    let runtime = runtime_dir(tmp.path(), "run");
    let out = server_command_at(&server_exe, tmp.path(), &runtime)
        .env("PATH", &bin)
        .stderr(Stdio::piped())
        .output()
        .expect("run the copied jetty-server");
    let said = String::from_utf8_lossy(&out.stderr);

    let sock = runtime.join("jetty").join("server.sock");
    let server = connect_at(&sock)
        .ok()
        .and_then(|s| peer_pid(&s))
        .and_then(|pid| Stray::open(pid, "jetty-server"));
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{said}",
        out.status
    );
    let server = server.expect("the server answers");
    assert_eq!(said.lines().count(), 1, "one warning line; stderr:\n{said}");
    assert!(
        said.contains("jetty-keeper") && said.contains("without the keeper"),
        "the warning names the cause; stderr:\n{said}"
    );
    assert!(keeper_pid(tmp.path()).is_none(), "a keeper started");
    assert!(server.stop(LIVENESS), "the server kept running");
}

#[test]
fn a_start_the_keeper_cannot_take_falls_back_to_a_plain_start() {
    // A keeper answers, but the environment is over the keeper's packet cap, so the start cannot be sent to it.
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let out = server_command(tmp.path(), &runtime)
        .env("JETTY_TEST_BIG", "x".repeat(70 * 1024))
        .stderr(Stdio::piped())
        .output()
        .expect("run jetty-server");
    let said = String::from_utf8_lossy(&out.stderr);

    let sock = runtime.join("jetty").join("server.sock");
    let server = connect_at(&sock)
        .ok()
        .and_then(|s| peer_pid(&s))
        .and_then(|pid| Stray::open(pid, "jetty-server"));
    let keeper = keeper_pid(tmp.path()).and_then(|pid| Stray::open(pid, "jetty-keeper"));
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{said}",
        out.status
    );
    let server = server.expect("the server answers");
    assert_eq!(said.lines().count(), 1, "one warning line; stderr:\n{said}");
    assert!(
        said.contains("without the keeper") && said.contains("byte cap"),
        "the warning names the cause; stderr:\n{said}"
    );
    // The keeper it reached holds nothing and runs no server: it exits once the starter has gone.
    assert!(
        keeper.is_none_or(|k| k.exits_within(LIVENESS)),
        "the keeper kept running; {}",
        keeper_log(tmp.path())
    );
    assert!(server.stop(LIVENESS), "the server kept running");
}
