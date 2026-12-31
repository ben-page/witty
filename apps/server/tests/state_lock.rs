//! Two servers never share a state folder (#299): a server whose state folder
//! another server holds exits with an error before it listens, and the first
//! server keeps running. Started the usual way (no `--foreground`, so through
//! the keeper), the second server's starter says why on stderr (#344).
//!
//! A server that was killed is not running, though a program it was starting can hold copies of its locks and its
//! socket for a moment: the next server waits for them (#840).
//!
//! Each server runs with every XDG directory and `HOME` in temp dirs, so it can
//! never reach a server the user is running; the test signals only the
//! children it spawned, and the keeper it caused, checked by name.
#![allow(clippy::expect_used)]

mod support;

use std::io::Read as _;
use std::os::fd::{AsFd, BorrowedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use support::{Stray, keeper_log, keeper_pid, require_keeper, runtime_dir, server_command};
use witty_platform::{connect_at, peer_pid};

/// How long each step waits: twice this stays under the 30 s after which the
/// first server, with no client, exits on its own.
const LIVENESS: Duration = Duration::from_secs(12);

/// A child process killed and reaped on drop, so a test that panics leaves
/// nothing running.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// [`server_command`] with `--foreground`; its stderr goes to `log`.
fn server(tmp: &Path, runtime: &Path, log: &Path) -> ChildGuard {
    let err = std::fs::File::create(log).expect("log file");
    server_command(tmp, runtime)
        .arg("--foreground")
        .stderr(err)
        .spawn()
        .map(ChildGuard)
        .expect("spawn witty-server")
}

/// Waits for `child` to exit, failing after [`LIVENESS`].
fn exit_of(child: &mut ChildGuard, what: &str) -> ExitStatus {
    let deadline = Instant::now() + LIVENESS;
    loop {
        if let Some(status) = child.0.try_wait().expect("try_wait") {
            return status;
        }
        assert!(Instant::now() < deadline, "{what} kept running");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits until `path` exists, failing if `child` exits first.
fn wait_for(path: &Path, child: &mut ChildGuard) {
    let deadline = Instant::now() + LIVENESS;
    while !path.exists() {
        if let Some(status) = child.0.try_wait().expect("try_wait") {
            panic!("the server exited ({status}) before {}", path.display());
        }
        assert!(Instant::now() < deadline, "no {}", path.display());
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What a child process of a test is told to leave behind: the sandbox.
const LEAVE: &str = "WITTY_TEST_LEAVE_BEHIND";

/// Not a test by itself: run by [`a_killed_servers_leftovers_are_waited_for`] in a process of its own, it takes what a
/// server has, gives a program copies of it that go once `<sandbox>/hold` does, and ends as a killed server would,
/// cleaning nothing up.
#[test]
fn leaves_a_killed_servers_socket_and_locks() {
    let Some(tmp) = std::env::var_os(LEAVE).map(PathBuf::from) else {
        return;
    };
    let dir = tmp.join("run").join("witty");
    witty_platform::create_private_dir_all(&dir).expect("the runtime folder");
    let server = witty_platform::lock_server(&dir).expect("the server lock");
    let state = witty_platform::lock_state(&tmp.join("state").join("witty")).expect("the state");
    let listener = witty_platform::listen_at(&dir.join("server.sock")).expect("listen");
    let copy = |fd: BorrowedFd<'_>| Stdio::from(fd.try_clone_to_owned().expect("a copy"));
    Command::new("/bin/sh")
        .args(["-c", "while [ -e \"$1\" ]; do sleep 0.02; done", "sh"])
        .arg(tmp.join("hold"))
        .stdin(copy(server.as_fd()))
        .stdout(copy(state.as_fd()))
        .stderr(Stdio::from(witty_platform::listener_into_fd(listener)))
        .spawn()
        .expect("the program that holds them");
    std::process::exit(0);
}

/// A server killed while it starts a program leaves that program's process copies of its locks and its socket, until it
/// runs the program. A connection to the socket then succeeds, but nobody answers it.
#[test]
fn a_killed_servers_leftovers_are_waited_for() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let hold = tmp.path().join("hold");
    std::fs::write(&hold, "").expect("the hold file");
    let left = Command::new(std::env::current_exe().expect("this test"))
        .args(["--exact", "leaves_a_killed_servers_socket_and_locks"])
        .env(LEAVE, tmp.path())
        .stdout(Stdio::null())
        .status()
        .expect("run the helper");
    assert!(left.success(), "{left}");
    let socket = runtime.join("witty").join("server.sock");
    connect_at(&socket).expect("the dead server's socket seems to answer");

    let log = tmp.path().join("next.log");
    let mut next = server(tmp.path(), &runtime, &log);
    let read = || std::fs::read_to_string(&log).unwrap_or_default();
    let deadline = Instant::now() + LIVENESS;
    while !read().contains("waiting for its lock") {
        let ended = next.0.try_wait().expect("try_wait");
        assert!(ended.is_none(), "exited with {ended:?}; log:\n{}", read());
        assert!(Instant::now() < deadline, "no wait; log:\n{}", read());
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::remove_file(&hold).expect("let the program go");

    let own = Some(next.0.id());
    let deadline = Instant::now() + LIVENESS;
    while connect_at(&socket).ok().and_then(|s| peer_pid(&s)) != own {
        let ended = next.0.try_wait().expect("try_wait");
        assert!(ended.is_none(), "exited with {ended:?}; log:\n{}", read());
        assert!(Instant::now() < deadline, "no answer; log:\n{}", read());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_second_server_on_the_same_state_folder_refuses_to_start() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let run_a = runtime_dir(tmp.path(), "run-a");
    let run_b = runtime_dir(tmp.path(), "run-b");
    let mut a = server(tmp.path(), &run_a, &tmp.path().join("a.log"));
    let sock_a = run_a.join("witty").join("server.sock");
    wait_for(&sock_a, &mut a);

    let mut b = server(tmp.path(), &run_b, &tmp.path().join("b.log"));
    let status = exit_of(&mut b, "the second server");
    let log = std::fs::read_to_string(tmp.path().join("b.log")).expect("read log");
    assert!(!status.success(), "exited with {status}; log:\n{log}");
    assert!(log.contains("state folder"), "log:\n{log}");
    assert!(
        !run_b.join("witty").join("server.sock").exists(),
        "the second server listened"
    );
    assert!(
        a.0.try_wait().expect("try_wait").is_none(),
        "the first server stopped"
    );
}

#[test]
fn a_second_server_started_in_the_background_says_why_it_did_not_start() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let run_a = runtime_dir(tmp.path(), "run-a");
    let run_b = runtime_dir(tmp.path(), "run-b");
    let mut a = server(tmp.path(), &run_a, &tmp.path().join("a.log"));
    wait_for(&run_a.join("witty").join("server.sock"), &mut a);

    let started = Instant::now();
    let mut b = server_command(tmp.path(), &run_b)
        .stderr(Stdio::piped())
        .spawn()
        .map(ChildGuard)
        .expect("spawn witty-server");
    let status = exit_of(&mut b, "the daemonizing server");
    let took = started.elapsed();
    let mut err = String::new();
    b.0.stderr
        .take()
        .expect("piped stderr")
        .read_to_string(&mut err)
        .expect("read stderr");
    // The starter fails only once the keeper has reaped a server that exited,
    // so none outlives the test.
    let keeper = keeper_pid(tmp.path()).and_then(|pid| Stray::open(pid, "witty-keeper"));
    assert!(
        !status.success(),
        "exited with {status}; stderr:\n{err}{}",
        keeper_log(tmp.path())
    );
    let state = tmp.path().join("state").join("witty");
    assert_eq!(
        err,
        format!(
            "another server uses the state folder ({})\n",
            state.display()
        ),
        "stderr"
    );
    assert!(took < Duration::from_secs(5), "took {took:?}");
    let log = std::fs::read_to_string(tmp.path().join("state/witty/server.log"))
        .expect("read the background server's log");
    assert!(log.contains("refusing to start"), "log:\n{log}");
    assert!(
        !run_b.join("witty").join("server.sock").exists(),
        "the second server listened"
    );
    assert!(
        a.0.try_wait().expect("try_wait").is_none(),
        "the first server stopped"
    );
    // Its only server gone, the keeper exits by itself (it may have already).
    assert!(
        keeper.is_none_or(|k| k.exits_within(LIVENESS)),
        "the keeper kept running; {}",
        keeper_log(tmp.path())
    );
    assert!(
        keeper_pid(tmp.path()).is_some(),
        "no keeper started; {}",
        keeper_log(tmp.path())
    );
    assert!(
        !run_b.join("witty").join("keeper.sock").exists(),
        "keeper.sock is left"
    );
}
