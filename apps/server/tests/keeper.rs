//! A server started the usual way (no `--foreground`) runs as the keeper's child (ADR-0037, #372): `witty-server`
//! asks the keeper to start it, starting the keeper first when none runs. That server registers each terminal with
//! the keeper, and ending a terminal closes the keeper's copy, so its program gets its hangup. A server killed with
//! `SIGKILL` is restarted by the keeper at once, and the new server takes the terminals over: their programs keep
//! running, and are usable in a new window. A server that should have a keeper and has none tells its windows so
//! (ADR-0050, #441).
//!
//! Sandboxed (see `support`): the keeper and the server can never reach the user's own. Each test stops the server
//! it caused and checks that the keeper then exits by itself; anything still running at a panic is killed.
#![allow(clippy::expect_used)]

mod support;

use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use support::keeper::*;
use support::{
    Stray, held, keeper_log, keeper_pid, require_keeper, runtime_dir, server_command,
    server_command_at,
};
use witty_platform::{Stream, connect_at, peer_pid};
use witty_protocol::CrashProtectionOffView::{self, KeeperLost, NoKeeper};
use witty_protocol::{ClientMsg, ServerMsg};
use witty_server::Intervals;

/// A terminal that a busy machine starts later than production allows is still started, so the window waiting for it is
/// not closed (#840). A server the keeper starts in place of a killed one is as patient.
#[test]
fn a_start_slower_than_productions_limit_still_opens() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let limit = Intervals::default().start_wait;
    let late = (limit + limit / 10).as_millis().to_string();
    let env: [(&str, &OsStr); 1] = [("WITTY_TEST_SLOW_START_MS", late.as_ref())];
    let (mut started, stream) = start_with(tmp.path(), &runtime, None, &env);
    let (window, _) = first_terminal(stream);
    drop(window);

    let mut window = Window::attach(started.crash_server(tmp.path(), &runtime));
    window.workspace(|w| !w.tabs.is_empty());
    window.send(&ClientMsg::NewTab { cwd_from: None });
    window.workspace(|w| w.tabs.len() == 2);

    started.stop(tmp.path());
}

#[test]
fn the_server_is_the_keepers_child() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let out = server_command(tmp.path(), &runtime)
        .stderr(Stdio::piped())
        .output()
        .expect("run witty-server");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{said}{}",
        out.status,
        keeper_log(tmp.path())
    );

    let sock = runtime.join("witty").join("server.sock");
    let stream = connect_at(&sock).expect("the server answers");
    let server_pid = peer_pid(&stream).expect("the server's pid");
    drop(stream);
    let server = Stray::open(server_pid, "witty-server").expect("the server runs");
    assert!(
        cmdline(server_pid).contains("--foreground --keeper"),
        "a server the keeper started does not register with it: {}",
        cmdline(server_pid)
    );
    assert!(
        !cmdline(server_pid).contains("--no-keeper"),
        "a server the keeper started is told it has none: {}",
        cmdline(server_pid)
    );
    let keeper_pid = keeper_pid(tmp.path());
    let keeper = keeper_pid.and_then(|pid| Stray::open(pid, "witty-keeper"));
    assert_eq!(
        Some(parent_of(server_pid)),
        keeper_pid,
        "the server's parent is not the keeper; {}",
        keeper_log(tmp.path())
    );

    // Neither pins the folder `witty-server` was started in (this test's) for its whole life.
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
        !runtime.join("witty").join("keeper.sock").exists(),
        "keeper.sock is left"
    );
}

/// A server spawned by the test itself, killed and reaped on drop, so a test that panics leaves nothing running.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A server started by a `witty-server` that found no keeper.
struct Unkept {
    server: Stray,
    pid: u32,
    /// What the starter wrote to its stderr.
    said: String,
}

/// Runs a copy of `witty-server` in the sandbox `tmp`, alone in its folder and with nothing else on `PATH`, so it finds
/// no keeper to start, and connects to the server it started.
fn start_without_a_keeper(tmp: &Path, runtime: &Path) -> (Unkept, Stream) {
    let exe = server_without_a_keeper(tmp);
    let bin = exe.parent().expect("the copy's folder");
    use_sh(tmp);
    let out = poll("the copied witty-server runs", || {
        let mut cmd = server_command_at(&exe, tmp, runtime);
        match cmd.env("PATH", bin).stderr(Stdio::piped()).output() {
            Err(e) if e.kind() == ErrorKind::ExecutableFileBusy => None,
            out => Some(out.expect("run the copied witty-server")),
        }
    });
    let said = String::from_utf8_lossy(&out.stderr).into_owned();

    // Found before any assertion, so a failing test still ends it. The starter also succeeds with the server still
    // starting, so that one is waited for.
    let sock = runtime.join("witty").join("server.sock");
    let answering = || {
        let stream = connect_at(&sock).ok()?;
        let pid = peer_pid(&stream)?;
        Some((Stray::open(pid, "witty-server")?, pid, stream))
    };
    let server = if out.status.success() {
        Some(poll("the server answers", answering))
    } else {
        answering()
    };
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{said}",
        out.status
    );
    let (server, pid, stream) = server.expect("the server answers");
    (Unkept { server, pid, said }, stream)
}

/// What `window` has been told once it opened its Overview: its notices that say crash protection is off, and what the
/// newest Overview says of it.
fn told(window: &mut Window) -> (Vec<CrashProtectionOffView>, Option<CrashProtectionOffView>) {
    let barrier = 1;
    window.send(&ClientMsg::SubscribeOverview { on: true });
    window.send(&ClientMsg::Sync { id: barrier });
    let mut notices = Vec::new();
    let mut overview = None;
    let deadline = Instant::now() + LIVENESS;
    loop {
        match window.next(deadline).expect("the sync's answer") {
            ServerMsg::Synced { id } if id == barrier => break,
            ServerMsg::Notice { text } => notices.extend(reasons(&text)),
            ServerMsg::Overview(view) => overview = Some(view.crash_protection_off),
            _ => {}
        }
    }
    (notices, overview.expect("an Overview"))
}

/// The reasons the notice `text` gives for crash protection being off. A window's attach has one notice, so it may hold
/// other lines.
fn reasons(text: &str) -> Vec<CrashProtectionOffView> {
    text.lines()
        .filter_map(|line| {
            [KeeperLost, NoKeeper]
                .into_iter()
                .find(|why| why.lines().join(" ") == line)
        })
        .collect()
}

#[test]
fn a_missing_keeper_falls_back_to_a_plain_start() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (Unkept { server, pid, said }, stream) = start_without_a_keeper(tmp.path(), &runtime);
    drop(stream);
    assert!(
        !cmdline(pid).contains("--keeper"),
        "a plain start asks for a keeper: {}",
        cmdline(pid)
    );
    assert_eq!(said.lines().count(), 1, "one warning line; stderr:\n{said}");
    assert!(
        said.contains("witty-keeper") && said.contains("without the keeper"),
        "the warning names the cause; stderr:\n{said}"
    );
    assert!(keeper_pid(tmp.path()).is_none(), "a keeper started");
    assert!(server.stop(LIVENESS), "the server kept running");
}

/// A server started for want of a keeper tells its first window, says so in every Overview, and logs why (#441).
#[test]
fn a_start_without_a_keeper_tells_its_first_window() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (started, stream) = start_without_a_keeper(tmp.path(), &runtime);

    let mut first = Window::attach(stream);
    assert_eq!(told(&mut first), (vec![NoKeeper], Some(NoKeeper)));
    let sock = runtime.join("witty").join("server.sock");
    let mut second = Window::attach(connect_at(&sock).expect("the server answers"));
    assert_eq!(told(&mut second), (vec![], Some(NoKeeper)));

    let log = server_log(tmp.path());
    let why = log.lines().find(|l| {
        l.contains("WARN")
            && l.contains(
                "started without the keeper: terminals will not outlive a crash of this server",
            )
    });
    assert!(
        why.is_some_and(|l| l.contains("witty-keeper")),
        "server.log does not say why; server.log:\n{log}"
    );
    assert!(started.server.stop(LIVENESS), "the server kept running");
}

/// A server started by hand has no keeper on purpose and says nothing. One told to use a keeper that cannot reach it is
/// as unprotected as one started for want of a keeper, so it says the same, also when an upgrade's starter started it.
#[test]
fn only_a_server_that_should_have_a_keeper_says_it_has_none() {
    for (args, why) in [
        (&["--foreground"][..], None),
        (&["--foreground", "--keeper"], Some(NoKeeper)),
        (&["--foreground", "--keeper", "--take-over"], Some(NoKeeper)),
    ] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let runtime = runtime_dir(tmp.path(), "run");
        use_sh(tmp.path());
        let child = server_command(tmp.path(), &runtime)
            .args(args)
            .stderr(Stdio::null())
            .spawn()
            .map(ChildGuard)
            .expect("spawn witty-server");
        let sock = runtime.join("witty").join("server.sock");
        let stream = poll("the server answers", || connect_at(&sock).ok());
        let server = Stray::open(child.0.id(), "witty-server").expect("the server runs");

        let mut window = Window::attach(stream);
        assert_eq!(
            told(&mut window),
            (why.into_iter().collect(), why),
            "{args:?}"
        );
        assert!(server.stop(LIVENESS), "{args:?}: the server kept running");
    }
}

/// Restarting Witty after its keeper died gives it a keeper again, as the notice says (#442).
#[test]
fn a_restart_after_the_keeper_died_turns_protection_back_on() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (unprotected, stream) = start(tmp.path(), &runtime, None);
    let mut window = Window::attach(stream);
    assert_eq!(told(&mut window), (vec![], None), "before the loss");

    assert!(
        unprotected.keeper.kill(LIVENESS),
        "the keeper outlived SIGKILL"
    );
    let (mut notices, mut overview) = (Vec::new(), None);
    let deadline = Instant::now() + LIVENESS;
    while notices.is_empty() || overview.is_none() {
        match window.next(deadline) {
            Ok(ServerMsg::Notice { text }) => notices.extend(reasons(&text)),
            Ok(ServerMsg::Overview(view)) => overview = view.crash_protection_off,
            Ok(_) => {}
            Err(e) => panic!("not told of the loss ({e}): {notices:?}, {overview:?}"),
        }
    }
    assert_eq!((notices, overview), (vec![KeeperLost], Some(KeeperLost)));
    assert!(unprotected.server.stop(LIVENESS), "the server kept running");

    let (started, stream) = start(tmp.path(), &runtime, None);
    assert_ne!(started.keeper_pid, unprotected.keeper_pid, "no new keeper");
    let (mut window, term) = first_terminal(stream);
    assert_eq!(told(&mut window), (vec![], None), "after the restart");
    poll("the new keeper holds the window's terminal", || {
        held(&runtime).into_iter().find(|h| h.terminal == term)
    });
    started.stop(tmp.path());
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
        .env("WITTY_TEST_BIG", &big)
        .stderr(Stdio::piped())
        .output()
        .expect("run witty-server");
    let said = String::from_utf8_lossy(&out.stderr);

    // Both found before any assertion, so a failing test still ends them.
    let keeper =
        keeper_pid(tmp.path()).and_then(|pid| Some((pid, Stray::open(pid, "witty-keeper")?)));
    let sock = runtime.join("witty").join("server.sock");
    let server = connect_at(&sock)
        .ok()
        .and_then(|s| peer_pid(&s))
        .and_then(|pid| Some((pid, Stray::open(pid, "witty-server")?)));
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
    let want = format!("WITTY_TEST_BIG={big}");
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
