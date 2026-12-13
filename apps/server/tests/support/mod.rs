//! What the tests that start `jetty-server` share: the sandboxed command, and, for a start that goes through the
//! keeper (no `--foreground`), the keeper binary it finds, the keeper's pid and the processes it starts; the upgrade
//! tests' harness is [`upgrade`].
//!
//! Every server and keeper runs with each XDG directory and `HOME` in temp dirs, so it can never reach the user's
//! own; a test signals only processes it caused, opened by pid and checked by name.

#[allow(
    dead_code,
    reason = "only the upgrade tests use it, and each uses a part of it"
)]
pub mod upgrade;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use jetty_platform::{ProcessHandle, Signal};

/// A private runtime directory `<tmp>/<name>`.
pub fn runtime_dir(tmp: &Path, name: &str) -> PathBuf {
    let dir = tmp.join(name);
    std::fs::create_dir(&dir).expect("runtime dir");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
        .expect("chmod runtime dir");
    dir
}

/// `jetty-server` with its own runtime directory and the state, config and
/// home directories under `tmp`, stdin and stdout closed.
pub fn server_command(tmp: &Path, runtime: &Path) -> Command {
    server_command_at(Path::new(env!("CARGO_BIN_EXE_jetty-server")), tmp, runtime)
}

/// [`server_command`] running the server executable at `exe`.
#[allow(
    dead_code,
    reason = "not every test crate that shares this module runs another executable"
)]
pub fn server_command_at(exe: &Path, tmp: &Path, runtime: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.env("XDG_RUNTIME_DIR", runtime)
        .env("XDG_STATE_HOME", tmp.join("state"))
        .env("XDG_CONFIG_HOME", tmp.join("config"))
        .env("HOME", tmp)
        .env("SHELL", "/bin/sh")
        .env_remove("JETTY_LOG")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    cmd
}

/// The commands that build the keeper and the client, for failure messages.
const BUILD_KEEPER: &str = "cargo build -p jetty-keeper-app";
const BUILD_CLIENT: &str = "cargo build -p jetty-client-app";

/// Fails unless `jetty-keeper` sits beside the server under test, where the server looks first; see [`require_built`].
pub fn require_keeper() {
    require_built("jetty-keeper", BUILD_KEEPER);
}

/// Fails unless `jetty`, the client, sits beside the server under test: a take-over refuses without it (the windows
/// relaunch as the client of the new build); see [`require_built`].
#[allow(
    dead_code,
    reason = "not every test crate that shares this module runs a take-over"
)]
pub fn require_client() {
    require_built("jetty", BUILD_CLIENT);
}

/// Fails unless the executable `name` sits beside the server under test and, when cargo's dep-info for it
/// (`<name>.d`) sits beside it too, is newer than every source file that build read.
/// `cargo test --workspace` (the gate) builds the keeper and the client fresh, because each has an integration test
/// of its own (`apps/keeper/tests`, `apps/client/tests`) and cargo builds a package's binaries for those, but it
/// writes no `.d` file there, only `cargo build` does, so without the file only the binary's presence is checked.
/// `cargo test -p jetty-server-app` alone builds neither, so after a `cargo build` one can be stale, and the server
/// would then run an old keeper or one from `PATH`.
fn require_built(name: &str, command: &str) {
    let exe = Path::new(env!("CARGO_BIN_EXE_jetty-server")).with_file_name(name);
    let built = std::fs::metadata(&exe)
        .and_then(|m| m.modified())
        .unwrap_or_else(|_| panic!("no {}: run `{command}`", exe.display()));
    let dep_info = exe.with_file_name(format!("{name}.d"));
    let deps = match std::fs::read_to_string(&dep_info) {
        Ok(deps) => deps,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => panic!("read {}: {e}; run `{command}`", dep_info.display()),
    };
    if let Some(newer) = newer_sources(&deps, built).first() {
        panic!(
            "{} is older than {}: run `{command}`",
            exe.display(),
            newer.display()
        );
    }
}

/// The sources a dep-info file lists (`<target>: <source> <source> ...`; no workspace path holds a space) that
/// were changed after `built`. A source that is gone counts as changed.
fn newer_sources(dep_info: &str, built: SystemTime) -> Vec<PathBuf> {
    let Some((_, sources)) = dep_info.lines().next().and_then(|l| l.split_once(": ")) else {
        return Vec::new();
    };
    sources
        .split_whitespace()
        .map(PathBuf::from)
        .filter(|p| {
            std::fs::metadata(p)
                .and_then(|m| m.modified())
                .map_or(true, |changed| changed > built)
        })
        .collect()
}

/// The keeper's log in the sandbox `tmp`, for failure messages.
pub fn keeper_log(tmp: &Path) -> String {
    let path = tmp.join("state").join("jetty").join("keeper.log");
    format!(
        "keeper.log:\n{}",
        std::fs::read_to_string(path).unwrap_or_default()
    )
}

/// The pid of the latest keeper that started in the sandbox `tmp`, from its log line `keeper started pid=<pid>`.
pub fn keeper_pid(tmp: &Path) -> Option<u32> {
    let log = std::fs::read_to_string(tmp.join("state").join("jetty").join("keeper.log")).ok()?;
    let line = log.lines().rev().find(|l| l.contains("keeper started"))?;
    let (_, pid) = line.split_once("pid=")?;
    pid.split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// A process the test caused but did not spawn (the keeper, a server the keeper started), held through a pidfd and
/// killed on drop unless it has exited, so a test that panics leaves nothing running.
pub struct Stray(ProcessHandle);

impl Stray {
    /// The running process `pid`, if its name is `name`: a pid read from a log or a socket may have exited, and
    /// another process taken it.
    pub fn open(pid: u32, name: &str) -> Option<Self> {
        let handle = ProcessHandle::open(pid).ok()?;
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        (comm.trim_end() == name && !handle.has_exited()).then_some(Self(handle))
    }

    /// Sends `SIGTERM` and waits up to `wait` for the exit; `false` if it still runs.
    #[allow(
        dead_code,
        reason = "not every test crate that shares this module stops a process"
    )]
    pub fn stop(&self, wait: Duration) -> bool {
        self.0.send_signal(Signal::Term).expect("SIGTERM");
        self.exits_within(wait)
    }

    /// Sends `SIGTERM` and returns at once.
    #[allow(
        dead_code,
        reason = "not every test crate that shares this module signals a process"
    )]
    pub fn term(&self) {
        self.0.send_signal(Signal::Term).expect("SIGTERM");
    }

    /// Sends `SIGKILL` through its pidfd and waits up to `wait` for the exit; `false` if it still runs. Never panics,
    /// so a guard's `drop` may call it.
    #[allow(
        dead_code,
        reason = "not every test crate that shares this module kills a process"
    )]
    pub fn kill(&self, wait: Duration) -> bool {
        self.0.send_signal(Signal::Kill).is_ok() && self.0.wait_exit(wait).unwrap_or(false)
    }

    /// Whether it has exited.
    #[allow(
        dead_code,
        reason = "not every test crate that shares this module asks"
    )]
    pub fn has_exited(&self) -> bool {
        self.0.has_exited()
    }

    /// Whether it exits within `wait`.
    pub fn exits_within(&self, wait: Duration) -> bool {
        self.0.wait_exit(wait).expect("wait for an exit")
    }
}

impl Drop for Stray {
    fn drop(&mut self) {
        if !self.0.has_exited() {
            let _ = self.0.send_signal(Signal::Kill);
            let _ = self.0.wait_exit(Duration::from_secs(5));
        }
    }
}

/// What the keeper in `runtime` holds, asked as a starter would (any connection may list); each answer within 20 s.
#[allow(
    dead_code,
    reason = "not every test crate that shares this module asks the keeper"
)]
pub fn held(runtime: &Path) -> Vec<jetty_protocol::keeper::HeldTerminal> {
    use jetty_platform::{
        keeper_socket_in, recv_with_fds, send_with_fds, seq_connect_at, wait_readable,
    };
    use jetty_protocol::keeper::{
        FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
    };
    let stream =
        seq_connect_at(&keeper_socket_in(&runtime.join("jetty"))).expect("connect to the keeper");
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let mut ask = |msg: &ToKeeper| -> FromKeeper {
        send_with_fds(&stream, &encode(msg).expect("encode"), &[]).expect("send");
        assert!(
            wait_readable(&stream, Some(Duration::from_secs(20))).expect("wait"),
            "no answer"
        );
        let (n, _) = recv_with_fds(&stream, &mut buf, 0).expect("receive");
        decode(&buf[..n]).expect("decode")
    };
    let hello = ToKeeper::Hello {
        proto: KEEPER_PROTO,
        role: Role::Starter,
    };
    assert!(matches!(ask(&hello), FromKeeper::Welcome { .. }));
    match ask(&ToKeeper::List) {
        FromKeeper::Held { terminals } => terminals,
        other => panic!("the list answered {other:?}"),
    }
}
