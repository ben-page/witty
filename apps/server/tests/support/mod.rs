//! What the tests that start `witty-server` share: the sandboxed command, and, for a start that goes through the
//! keeper (no `--foreground`), the keeper binary it finds, the keeper's pid and the processes it starts; the upgrade
//! tests' harness is [`upgrade`], and the systemd units a test may start and change are in [`systemd`].
//!
//! Every server and keeper runs with each XDG directory and `HOME` in temp dirs, so it can never reach the user's
//! own; a test signals only processes it caused, opened by pid and checked by name.

#[allow(
    dead_code,
    reason = "only the upgrade tests use it, and each uses a part of it"
)]
pub mod upgrade;

#[allow(
    dead_code,
    reason = "only the keeper tests use it, and each uses a part of it"
)]
pub mod keeper;

#[allow(
    dead_code,
    reason = "only the tests that start in a systemd unit use it, and each uses a part of it"
)]
pub mod systemd;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use witty_agents::{ClaudeCodeAdapter, ClaudeConfig};
use witty_core::{AgentAdapter, ConsentState, MessagingAnswer, MessagingAnswers, MessagingStore};
use witty_persist::JsonMessagingStore;
use witty_platform::{ProcessHandle, Signal};

/// A private runtime directory `<tmp>/<name>`.
pub fn runtime_dir(tmp: &Path, name: &str) -> PathBuf {
    let dir = tmp.join(name);
    std::fs::create_dir(&dir).expect("runtime dir");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
        .expect("chmod runtime dir");
    dir
}

/// Makes the script `text` the program at `path`. Another process writes it: a child that a test beside this one forks
/// has every file open that this process has, until it execs, and a program that is open for writing cannot be started
/// ("Text file busy").
#[allow(
    dead_code,
    reason = "not every test crate that shares this module makes a program"
)]
pub fn write_program(path: &Path, text: &str) {
    let made = Command::new("sh")
        .args(["-c", r#"printf %s "$2" > "$1" && chmod 700 "$1""#, "sh"])
        .args([path.as_os_str(), text.as_ref()])
        .status()
        .expect("run sh");
    assert!(made.success(), "could not write {}", path.display());
}

/// Copies the program `from` to `to`, in another process as [`write_program`] does.
#[allow(
    dead_code,
    reason = "not every test crate that shares this module copies a program"
)]
pub fn copy_program(from: &Path, to: &Path) {
    let made = Command::new("cp").args([from, to]).status();
    assert!(
        made.expect("run cp").success(),
        "could not copy {} to {}",
        from.display(),
        to.display()
    );
}

/// `witty-server` with its own runtime directory and the state, config and
/// home directories under `tmp`, stdin and stdout closed. It starts no tray
/// helper: one built beside it would join the user's own session bus. A
/// terminal's start and a window's handshake may take a minute, which only
/// bounds a hang: a busy machine can exceed production's 2 s, and the window
/// is then closed (#840).
pub fn server_command(tmp: &Path, runtime: &Path) -> Command {
    server_command_at(Path::new(env!("CARGO_BIN_EXE_witty-server")), tmp, runtime)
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
        .env("WITTY_TRAY", "0")
        .env("WITTY_TEST_PATIENCE_MS", "60000")
        .env_remove("WITTY_LOG")
        // Agents' own folders are under `HOME` then.
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    cmd
}

/// Messages between agents are on for Claude Code in the sandbox `tmp`, set up by the server under test: the user's answer,
/// and what turning them on writes into Claude Code's settings. No command is run.
#[allow(
    dead_code,
    reason = "not every test crate that shares this module needs messages"
)]
pub fn turn_messages_on(tmp: &Path) {
    let server = std::fs::canonicalize(env!("CARGO_BIN_EXE_witty-server")).expect("the server");
    let config_dir = tmp.join(".claude");
    std::fs::create_dir_all(&config_dir).expect("Claude Code's folder");
    let adapter = ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: config_dir.clone(),
        hook_command: vec![server.to_str().expect("UTF-8").to_owned(), "hook".into()],
    });
    let claude = adapter.messaging().expect("messages");
    let settings = claude.settings().expect("settings").add(None);
    std::fs::write(config_dir.join("settings.json"), settings.expect("added")).expect("settings");
    let state = tmp.join("state").join("witty");
    std::fs::create_dir_all(&state).expect("the state folder");
    let answer = MessagingAnswer {
        state: Some(ConsentState::Added),
        set_up: claude.setup(None).map(|s| s.entry),
        ..MessagingAnswer::new(adapter.id())
    };
    JsonMessagingStore::new(&state)
        .save(&MessagingAnswers {
            items: vec![answer],
            ..MessagingAnswers::default()
        })
        .expect("the user's answer");
}

/// The commands that build the keeper and the client, for failure messages.
#[allow(
    dead_code,
    reason = "not every test crate that shares this module needs the keeper"
)]
const BUILD_KEEPER: &str = "cargo build -p witty-keeper-app";
const BUILD_CLIENT: &str = "cargo build -p witty-client-app";

/// Fails unless `witty-tray` sits beside the server under test; see [`require_built`].
#[allow(
    dead_code,
    reason = "not every test crate that shares this module needs the tray helper"
)]
pub fn require_tray() {
    require_built("witty-tray", "cargo build -p witty-tray-app");
}

/// Fails unless `witty-keeper` sits beside the server under test, where the server looks first; see [`require_built`].
#[allow(
    dead_code,
    reason = "not every test crate that shares this module needs the keeper"
)]
pub fn require_keeper() {
    require_built("witty-keeper", BUILD_KEEPER);
}

/// Fails unless `witty`, the client, sits beside the server under test: a take-over refuses without it (the windows
/// relaunch as the client of the new build); see [`require_built`].
#[allow(
    dead_code,
    reason = "not every test crate that shares this module runs a take-over"
)]
pub fn require_client() {
    require_built("witty", BUILD_CLIENT);
}

/// Fails unless the executable `name` sits beside the server under test and, when cargo's dep-info for it
/// (`<name>.d`) sits beside it too, is newer than every source file that file lists and that still exists.
/// `cargo test --workspace` (the gate) builds the keeper and the client fresh, because each has an integration test
/// of its own (`apps/keeper/tests`, `apps/client/tests`) and cargo builds a package's binaries for those, but it
/// writes no `.d` file there, only `cargo build` does, so without the file only the binary's presence is checked.
/// `cargo test -p witty-server-app` alone builds neither, so after a `cargo build` one can be stale, and the server
/// would then run an old keeper or one from `PATH`.
///
/// Only `cargo build` rewrites a `.d` file, and only when its list changes, so the file can be older than a binary
/// that `cargo test` has built since. It can then list a source that is gone, which [`newer_sources`] leaves out,
/// or one the binary no longer reads. An edit to such a source fails here though the binary is current, until the
/// named command rewrites the file.
fn require_built(name: &str, command: &str) {
    let exe = Path::new(env!("CARGO_BIN_EXE_witty-server")).with_file_name(name);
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

/// The sources a dep-info file lists (`<target>: <source> <source> ...`) that
/// were changed after `built`. A source that is gone is left out: the list may be older than the binary (see
/// [`require_built`]), and a tree that still builds after losing a source has an edit in the listed file that named
/// it (its `mod` line), which is reported.
fn newer_sources(dep_info: &str, built: SystemTime) -> Vec<PathBuf> {
    let Some((_, sources)) = dep_info.lines().next().and_then(|l| l.split_once(": ")) else {
        return Vec::new();
    };
    // Cargo writes a backslash before each space within a path.
    let mut parts = sources.split(' ');
    let mut newer = Vec::new();
    while let Some(first) = parts.next() {
        let mut path = first.to_owned();
        while path.ends_with('\\')
            && let Some(next) = parts.next()
        {
            path.pop();
            path.push(' ');
            path.push_str(next);
        }
        if std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .is_ok_and(|changed| changed > built)
        {
            newer.push(PathBuf::from(path));
        }
    }
    newer
}

/// The keeper's log in the sandbox `tmp`, for failure messages.
pub fn keeper_log(tmp: &Path) -> String {
    let path = tmp.join("state").join("witty").join("keeper.log");
    format!(
        "keeper.log:\n{}",
        std::fs::read_to_string(path).unwrap_or_default()
    )
}

/// The pid of the latest keeper that started in the sandbox `tmp`, from its log line `keeper started pid=<pid>`.
pub fn keeper_pid(tmp: &Path) -> Option<u32> {
    let log = std::fs::read_to_string(tmp.join("state").join("witty").join("keeper.log")).ok()?;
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
pub fn held(runtime: &Path) -> Vec<witty_protocol::keeper::HeldTerminal> {
    use witty_platform::{
        keeper_socket_in, recv_with_fds, send_with_fds, seq_connect_at, wait_readable,
    };
    use witty_protocol::keeper::{
        FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
    };
    let stream =
        seq_connect_at(&keeper_socket_in(&runtime.join("witty"))).expect("connect to the keeper");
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

#[cfg(test)]
mod tests {
    use super::*;

    /// When the binary these tests ask about was built.
    fn built() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000)
    }

    /// A file `name` in `dir`, last changed at `at`.
    fn source(dir: &Path, name: &str, at: SystemTime) -> PathBuf {
        let path = dir.join(name);
        std::fs::File::create(&path)
            .and_then(|file| file.set_modified(at))
            .expect("a source file with its time");
        path
    }

    /// A dep-info file's text for a binary that read `sources`.
    fn dep_info(sources: &[&Path]) -> String {
        let listed: Vec<_> = sources
            .iter()
            .map(|s| s.display().to_string().replace(' ', "\\ "))
            .collect();
        format!("/target\\ dir/debug/witty: {}\n", listed.join(" "))
    }

    #[test]
    fn a_listed_source_that_is_gone_is_not_a_change() {
        let dir = tempfile::tempdir().expect("temp dir");
        let kept = source(dir.path(), "kept.rs", built() - Duration::from_secs(60));
        let gone = dir.path().join("gone.rs");

        let newer = newer_sources(&dep_info(&[&kept, &gone]), built());

        assert_eq!(newer, Vec::<PathBuf>::new());
    }

    #[test]
    fn a_source_changed_after_the_build_is_reported_though_another_is_gone() {
        let dir = tempfile::tempdir().expect("temp dir");
        let gone = dir.path().join("gone.rs");
        let kept = source(dir.path(), "kept.rs", built() - Duration::from_secs(60));
        let checkout = dir.path().join("a checkout with spaces");
        std::fs::create_dir(&checkout).expect("checkout");
        let changed = built() + Duration::from_secs(60);
        let edited = source(&checkout, "edited  file.rs", changed);
        let other = source(dir.path(), "other.rs", changed);

        let newer = newer_sources(&dep_info(&[&gone, &edited, &kept, &other]), built());

        assert_eq!(newer, vec![edited, other]);
    }
}
