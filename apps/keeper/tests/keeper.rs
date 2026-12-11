//! The keeper process: one per user, it starts servers as its children and tells their starter how they ended,
//! and it answers only what each role may ask.
//!
//! Each keeper runs with `XDG_RUNTIME_DIR`, `XDG_STATE_HOME` and `HOME` in temp dirs, so it can never reach a
//! keeper or server the user is running; the test signals only the children it spawned.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use jetty_platform::{
    ProcessHandle, SeqStream, Signal, own_euid, recv_with_fds, send_with_fds, seq_connect_at,
    wait_readable,
};
use jetty_protocol::keeper::{
    FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
};

/// How long each step waits.
const LIVENESS: Duration = Duration::from_secs(12);

/// A child process killed and reaped on drop, so a test that panics leaves nothing running.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A sandbox: a private runtime directory and the state and home directories, under one temp dir.
struct Sandbox {
    tmp: tempfile::TempDir,
    runtime: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let runtime = tmp.path().join("run");
        std::fs::create_dir(&runtime).expect("runtime dir");
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700))
            .expect("chmod runtime dir");
        Self { tmp, runtime }
    }

    fn path(&self) -> &Path {
        self.tmp.path()
    }

    fn socket(&self) -> PathBuf {
        self.runtime.join("jetty").join("keeper.sock")
    }

    /// Starts `jetty-keeper` in the sandbox.
    fn keeper(&self) -> ChildGuard {
        Command::new(env!("CARGO_BIN_EXE_jetty-keeper"))
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("XDG_STATE_HOME", self.path().join("state"))
            .env("HOME", self.path())
            .env_remove("JETTY_LOG")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(ChildGuard)
            .expect("spawn jetty-keeper")
    }

    /// Starts a keeper and waits for its socket.
    fn running_keeper(&self) -> ChildGuard {
        let mut keeper = self.keeper();
        let deadline = Instant::now() + LIVENESS;
        while !self.socket().exists() {
            if let Some(status) = keeper.0.try_wait().expect("try_wait") {
                panic!(
                    "the keeper exited ({status}) before listening; {}",
                    self.log()
                );
            }
            assert!(Instant::now() < deadline, "no keeper.sock; {}", self.log());
            std::thread::sleep(Duration::from_millis(10));
        }
        keeper
    }

    /// The keeper's log, for failure messages.
    fn log(&self) -> String {
        let path = self.path().join("state").join("jetty").join("keeper.log");
        format!(
            "keeper.log:\n{}",
            std::fs::read_to_string(path).unwrap_or_default()
        )
    }

    /// Connects to the keeper and says `Hello` as `role`; returns the stream and the answer.
    fn hello(&self, role: Role) -> (SeqStream, Option<FromKeeper>) {
        let s = seq_connect_at(&self.socket()).expect("connect");
        assert_eq!(s.peer_uid().expect("peer uid"), own_euid());
        send(
            &s,
            &ToKeeper::Hello {
                proto: KEEPER_PROTO,
                role,
            },
        );
        let answer = recv(&s);
        (s, answer)
    }
}

fn send(s: &SeqStream, msg: &ToKeeper) {
    send_with_fds(s, &encode(msg).expect("encode"), &[]).expect("send");
}

/// The next message, or `None` once the keeper closed the connection; fails after [`LIVENESS`].
fn recv(s: &SeqStream) -> Option<FromKeeper> {
    recv_with(s).map(|(msg, _)| msg)
}

fn recv_with(s: &SeqStream) -> Option<(FromKeeper, Vec<OwnedFd>)> {
    assert!(
        wait_readable(s, Some(LIVENESS)).expect("poll"),
        "the keeper said nothing"
    );
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let (n, fds) = recv_with_fds(s, &mut buf, 2).expect("receive");
    if n == 0 && fds.is_empty() {
        return None;
    }
    Some((decode(&buf[..n]).expect("decode"), fds))
}

/// Waits for `child` to exit, failing after [`LIVENESS`].
fn exit_of(child: &mut ChildGuard, what: &str) -> ExitStatus {
    exit_within(child, LIVENESS, what)
}

/// Waits for `child` to exit, failing after `wait`.
fn exit_within(child: &mut ChildGuard, wait: Duration, what: &str) -> ExitStatus {
    let deadline = Instant::now() + wait;
    loop {
        if let Some(status) = child.0.try_wait().expect("try_wait") {
            return status;
        }
        assert!(Instant::now() < deadline, "{what} kept running");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The answer to a `Hello` in our protocol.
const WELCOME: Option<FromKeeper> = Some(FromKeeper::Welcome {
    proto: KEEPER_PROTO,
});

#[test]
fn a_second_keeper_exits_at_once() {
    let sandbox = Sandbox::new();
    let mut first = sandbox.running_keeper();
    let mut second = sandbox.keeper();
    let status = exit_of(&mut second, "the second keeper");
    assert!(status.success(), "exited with {status}; {}", sandbox.log());
    assert!(
        first.0.try_wait().expect("try_wait").is_none(),
        "the first keeper stopped"
    );
    let (_s, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME, "the first keeper still answers");
}

#[test]
fn start_server_runs_it_as_our_child_and_reports_its_exit() {
    let sandbox = Sandbox::new();
    let mut keeper = sandbox.running_keeper();
    let (s, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME);

    // A stand-in server: it writes its parent's pid, says a line on stdout naming two variables and its folder,
    // and exits 4. It runs with exactly the starter's environment (the keeper's own `HOME` does not reach it), in
    // `/`, so it pins no folder of whoever started the keeper.
    let ppid = sandbox.path().join("ppid");
    let log = sandbox.path().join("server.log");
    let script = format!(
        "echo $PPID > '{}'; echo \"started var=$JETTY_STARTER_VAR home=${{HOME-unset}} cwd=$(pwd)\"; exit 4",
        ppid.display()
    );
    send(
        &s,
        &ToKeeper::StartServer {
            exe: b"/bin/sh".to_vec(),
            args: vec![b"-c".to_vec(), script.into_bytes()],
            env: vec![(b"JETTY_STARTER_VAR".to_vec(), b"from-starter".to_vec())],
            log: log.as_os_str().as_encoded_bytes().to_vec(),
        },
    );
    let started = recv(&s);
    assert!(
        matches!(started, Some(FromKeeper::Started { pid }) if pid > 0),
        "{started:?}; {}",
        sandbox.log()
    );
    assert_eq!(
        recv(&s),
        Some(FromKeeper::ServerExited { code: Some(4) }),
        "{}",
        sandbox.log()
    );
    let parent = std::fs::read_to_string(&ppid).expect("read ppid");
    assert_eq!(
        parent.trim(),
        keeper.0.id().to_string(),
        "not the keeper's child"
    );
    let out = std::fs::read_to_string(&log).expect("read server log");
    assert!(
        out.contains("started var=from-starter home=unset cwd=/\n"),
        "server.log: {out}"
    );

    // Nothing held and no server: the keeper exits and removes its socket.
    let status = exit_of(&mut keeper, "the keeper");
    assert!(status.success(), "exited with {status}; {}", sandbox.log());
    assert!(!sandbox.socket().exists(), "keeper.sock is left");
    assert_eq!(recv(&s), None);
}

#[test]
fn an_empty_keeper_lists_nothing() {
    let sandbox = Sandbox::new();
    let _keeper = sandbox.running_keeper();
    let (s, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME);
    send(&s, &ToKeeper::List);
    assert_eq!(recv(&s), Some(FromKeeper::Held { terminals: vec![] }));
}

/// A newer peer (its `Hello` says a later version) is welcomed in the keeper's own version, which both then speak:
/// after an install, the server the keeper restarts is a newer build. Only version 0 is refused.
#[test]
fn a_newer_hello_is_welcomed_in_the_keepers_version_and_0_is_refused() {
    let sandbox = Sandbox::new();
    let _keeper = sandbox.running_keeper();
    let s = seq_connect_at(&sandbox.socket()).expect("connect");
    send(
        &s,
        &ToKeeper::Hello {
            proto: KEEPER_PROTO + 1,
            role: Role::Starter,
        },
    );
    assert_eq!(recv(&s), WELCOME, "{}", sandbox.log());
    send(&s, &ToKeeper::List);
    assert_eq!(recv(&s), Some(FromKeeper::Held { terminals: vec![] }));

    let s = seq_connect_at(&sandbox.socket()).expect("connect");
    send(
        &s,
        &ToKeeper::Hello {
            proto: 0,
            role: Role::Starter,
        },
    );
    assert_eq!(
        recv(&s),
        Some(FromKeeper::Refused {
            keeper_proto: KEEPER_PROTO
        })
    );
    assert_eq!(recv(&s), None, "the keeper closes the connection");
}

/// A packet the keeper cannot read (a newer peer's message, say) is skipped: the connection goes on.
#[test]
fn a_packet_the_keeper_cannot_read_is_skipped() {
    let sandbox = Sandbox::new();
    let _keeper = sandbox.running_keeper();
    let (s, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME);
    send_with_fds(&s, &[0x7f, 0x01], &[]).expect("send");
    send(&s, &ToKeeper::List);
    assert_eq!(
        recv(&s),
        Some(FromKeeper::Held { terminals: vec![] }),
        "{}",
        sandbox.log()
    );
    assert!(sandbox.log().contains("skipped"), "{}", sandbox.log());
}

#[test]
fn only_a_server_the_keeper_started_may_speak_as_one() {
    let sandbox = Sandbox::new();
    let _keeper = sandbox.running_keeper();
    // This test process is not a server the keeper started.
    let (_s, answer) = sandbox.hello(Role::Server);
    assert_eq!(answer, None, "{}", sandbox.log());
    let (_s, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME, "the keeper still answers");
}

#[test]
fn a_message_the_role_may_not_send_closes_the_connection() {
    let sandbox = Sandbox::new();
    let _keeper = sandbox.running_keeper();
    let (s, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME);
    send(&s, &ToKeeper::TakeOrphans);
    assert_eq!(recv(&s), None, "{}", sandbox.log());
    assert!(sandbox.log().contains("may not send"), "{}", sandbox.log());
}

/// A message the keeper refuses is logged by its name alone: a `StartServer` carries the starter's whole
/// environment (API keys among it), which never reaches `keeper.log`.
#[test]
fn a_refused_message_is_logged_without_its_fields() {
    let sandbox = Sandbox::new();
    let _keeper = sandbox.running_keeper();
    let s = seq_connect_at(&sandbox.socket()).expect("connect");
    // Not a hello first: the keeper closes the connection.
    send(
        &s,
        &ToKeeper::StartServer {
            exe: b"/bin/true".to_vec(),
            args: vec![],
            env: vec![(b"API_KEY".to_vec(), b"sk-secret-1234".to_vec())],
            log: b"/dev/null".to_vec(),
        },
    );
    assert_eq!(recv(&s), None);
    let log = sandbox.log();
    assert!(log.contains("StartServer"), "{log}");
    // Neither as text nor as the bytes a `Debug` of the message would print.
    let bytes = format!("{:?}", b"sk-secret-1234".to_vec());
    let inner = bytes.trim_start_matches('[').trim_end_matches(']');
    assert!(!log.contains("sk-secret-1234"), "{log}");
    assert!(!log.contains(inner), "{log}");
}

/// How long an idle keeper (nothing held, no server, no connection) waits before it exits: its grace of 6 s.
const IDLE_GRACE: Duration = Duration::from_secs(6);

#[test]
fn an_idle_keeper_exits_on_sigterm() {
    let sandbox = Sandbox::new();
    let mut keeper = sandbox.running_keeper();
    let handle = ProcessHandle::open(keeper.0.id()).expect("pidfd");
    handle.send_signal(Signal::Term).expect("SIGTERM");
    // Well inside the idle grace, so only the signal can have ended it.
    let status = exit_within(&mut keeper, IDLE_GRACE / 2, "the keeper after SIGTERM");
    assert!(status.success(), "exited with {status}; {}", sandbox.log());
    assert!(!sandbox.socket().exists(), "keeper.sock is left");
}

#[test]
fn a_keeper_nobody_asks_exits_after_its_grace() {
    let sandbox = Sandbox::new();
    let mut keeper = sandbox.running_keeper();
    let started = Instant::now();
    // A connection that only lists keeps nothing alive.
    let (s, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME);
    send(&s, &ToKeeper::List);
    assert_eq!(recv(&s), Some(FromKeeper::Held { terminals: vec![] }));
    let status = exit_of(&mut keeper, "the idle keeper");
    assert!(status.success(), "exited with {status}; {}", sandbox.log());
    assert!(
        started.elapsed() >= IDLE_GRACE / 2,
        "exited after {:?}, before its grace",
        started.elapsed()
    );
    assert!(!sandbox.socket().exists(), "keeper.sock is left");
    assert_eq!(recv(&s), None);
}
