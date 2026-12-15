//! A server started the usual way (no `--foreground`) runs as the keeper's child (ADR-0037, #372): `jetty-server`
//! asks the keeper to start it, starting the keeper first when none runs. That server registers each terminal with
//! the keeper, and ending a terminal closes the keeper's copy, so its program gets its hangup. A server killed with
//! `SIGKILL` is restarted by the keeper at once, and the new server takes the terminals over: their programs keep
//! running, and are usable in a new window.
//!
//! Sandboxed (see `support`): the keeper and the server can never reach the user's own. Each test stops the server
//! it caused and checks that the keeper then exits by itself; anything still running at a panic is killed.
#![allow(clippy::expect_used)]

mod support;

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use jetty_platform::{connect_at, peer_pid};
use jetty_protocol::ClientMsg;
use support::keeper::*;
use support::{
    Stray, held, keeper_log, keeper_pid, require_keeper, runtime_dir, server_command,
    server_command_at,
};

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
    assert!(
        cmdline(server_pid).contains("--foreground --keeper"),
        "a server the keeper started does not register with it: {}",
        cmdline(server_pid)
    );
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
    let server_pid = connect_at(&sock)
        .ok()
        .and_then(|s| peer_pid(&s))
        .expect("its pid");
    assert!(
        !cmdline(server_pid).contains("--keeper"),
        "a plain start asks for a keeper: {}",
        cmdline(server_pid)
    );
    assert_eq!(said.lines().count(), 1, "one warning line; stderr:\n{said}");
    assert!(
        said.contains("jetty-keeper") && said.contains("without the keeper"),
        "the warning names the cause; stderr:\n{said}"
    );
    assert!(keeper_pid(tmp.path()).is_none(), "a keeper started");
    assert!(server.stop(LIVENESS), "the server kept running");
}

/// An environment over the keeper's packet cap goes in a memory file beside the start (#440): the server still starts
/// as the keeper's child, with the whole environment, and the starter says nothing.
#[test]
fn a_large_environment_still_starts_through_the_keeper() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let big = "x".repeat(70 * 1024);
    let out = server_command(tmp.path(), &runtime)
        .env("JETTY_TEST_BIG", &big)
        .stderr(Stdio::piped())
        .output()
        .expect("run jetty-server");
    let said = String::from_utf8_lossy(&out.stderr);

    // Both found before any assertion, so a failing test still ends them.
    let keeper =
        keeper_pid(tmp.path()).and_then(|pid| Some((pid, Stray::open(pid, "jetty-keeper")?)));
    let sock = runtime.join("jetty").join("server.sock");
    let server = connect_at(&sock)
        .ok()
        .and_then(|s| peer_pid(&s))
        .and_then(|pid| Some((pid, Stray::open(pid, "jetty-server")?)));
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{said}",
        out.status
    );
    assert_eq!(said, "", "the starter said something");
    let (keeper_pid, keeper) = keeper.expect("the keeper runs");
    let (server_pid, server) = server.expect("the server answers");
    assert_eq!(
        parent_of(server_pid),
        keeper_pid,
        "the server's parent is not the keeper; {}",
        keeper_log(tmp.path())
    );
    assert!(
        cmdline(server_pid).contains("--keeper"),
        "the server does not register with the keeper: {}",
        cmdline(server_pid)
    );
    let environ = std::fs::read(format!("/proc/{server_pid}/environ")).expect("read environ");
    let want = format!("JETTY_TEST_BIG={big}");
    assert!(
        environ.split(|&b| b == 0).any(|var| var == want.as_bytes()),
        "the server's environment lacks the large variable"
    );
    assert!(server.stop(LIVENESS), "the server kept running");
    assert!(
        keeper.exits_within(LIVENESS),
        "the keeper kept running after its last server; {}",
        keeper_log(tmp.path())
    );
}

/// The keeper's copy of a master left open keeps a program from its hangup, an invisible process. The program here
/// ignores `SIGHUP` and reads the terminal, as an editor might, in the foreground of the tab's shell: only the
/// terminal's hangup ends it, and that comes only once every copy of the master is closed, the keeper's included.
#[test]
fn ending_a_terminal_hangs_up_its_program_with_a_keeper() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (started, stream) = start(tmp.path(), &runtime, None);

    let mut window = Window::attach(stream);
    window.workspace(|w| !w.tabs.is_empty());
    window.send(&ClientMsg::NewTab { cwd_from: None });
    let view = window.workspace(|w| w.tabs.len() == 2);
    let term = leaves(&view, 1)[0];

    // The keeper holds the new tab's terminal, with its shell's pid (the keeper's `List`).
    let shell_pid = poll("the keeper holds the new tab", || {
        held(&runtime)
            .into_iter()
            .find(|h| h.terminal == term)
            .map(|h| h.pid)
    });
    assert_eq!(
        parent_of(shell_pid),
        started.server_pid,
        "not the server's shell"
    );
    let shell = Stray::open(shell_pid, "sh").expect("the tab's shell runs");

    window.type_text(term, "sh -c 'trap \"\" HUP; exec cat'\r");
    let cat_pid = poll("the program in the shell's foreground", || {
        child_named(shell_pid, "cat")
    });
    let program = Stray::open(cat_pid, "cat").expect("the program runs");

    window.send(&ClientMsg::CloseTab {
        tab: view.tabs[1].id,
    });
    let hangup = Duration::from_secs(5);
    assert!(shell.exits_within(hangup), "the shell outlived its tab");
    assert!(
        program.exits_within(hangup),
        "the program in the closed tab never got its hangup; {}",
        keeper_log(tmp.path())
    );
    assert!(
        held(&runtime).iter().all(|h| h.terminal != term),
        "the keeper still holds the closed tab"
    );

    // Stopping the server closes the rest in the keeper, which then has nothing left and exits by itself.
    started.stop(tmp.path());
}
