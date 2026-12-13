//! The keeper process: one per user, it starts servers as its children and tells their starter how they ended,
//! and it answers only what each role may ask.
//!
//! Each keeper runs with `XDG_RUNTIME_DIR`, `XDG_STATE_HOME` and `HOME` in temp dirs, so it can never reach a
//! keeper or server the user is running; the test signals only the children it spawned.
//!
//! A server the keeper starts may be this test binary itself, running [`stand_in_server`]: a relay between the
//! keeper's socket and one the test listens on, so the test speaks as a server the keeper started.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use jetty_platform::{
    ProcessHandle, SCM_MAX_FD, SeqStream, Signal, own_euid, recv_with_fds, send_with_fds,
    seq_connect_at, seq_listen_at, wait_readable,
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

    /// Starter `starter` has the keeper start a stand-in server (this binary's [`stand_in_server`]) that says
    /// `Hello` as a server and `ServerInfo` with `build`: its pid and its keeper connection, through the relay.
    fn stand_in(&self, starter: &SeqStream, build: &str) -> (u32, SeqStream) {
        let relay = self.path().join(format!("{build}.sock"));
        let listener = seq_listen_at(&relay).expect("listen for the relay");
        let exe = std::env::current_exe().expect("the test binary");
        let bytes = |os: &std::ffi::OsStr| os.as_encoded_bytes().to_vec();
        send(
            starter,
            &ToKeeper::StartServer {
                exe: bytes(exe.as_os_str()),
                args: [STAND_IN, "--exact", "--ignored", "--quiet"]
                    .map(|a| a.as_bytes().to_vec())
                    .to_vec(),
                env: vec![
                    (b"XDG_RUNTIME_DIR".to_vec(), bytes(self.runtime.as_os_str())),
                    (b"JETTY_TEST_RELAY".to_vec(), bytes(relay.as_os_str())),
                ],
                log: bytes(self.path().join(format!("{build}.log")).as_os_str()),
            },
        );
        let answer = recv(starter);
        let Some(FromKeeper::Started { pid }) = answer else {
            panic!("{answer:?}; {}", self.log());
        };
        assert!(
            wait_readable(&listener, Some(LIVENESS)).expect("poll"),
            "the stand-in never connected; {}",
            self.log()
        );
        let server = listener.accept().expect("accept the relay");
        send(
            &server,
            &ToKeeper::Hello {
                proto: KEEPER_PROTO,
                role: Role::Server,
            },
        );
        assert_eq!(recv(&server), WELCOME, "{}", self.log());
        send(
            &server,
            &ToKeeper::ServerInfo {
                takeover_proto: 1,
                build: build.into(),
            },
        );
        (pid, server)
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

/// The test [`Sandbox::stand_in`] has the keeper run.
const STAND_IN: &str = "stand_in_server";

/// A stand-in server, run only by a keeper ([`Sandbox::stand_in`]): it relays every packet, with its descriptors,
/// between the keeper's socket and the test's at `JETTY_TEST_RELAY`, and exits once either side closes. In a test
/// run without that variable it does nothing.
#[test]
#[ignore = "run by the keeper as a stand-in server"]
fn stand_in_server() {
    let Some(relay) = std::env::var_os("JETTY_TEST_RELAY") else {
        return;
    };
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"));
    let keeper = std::sync::Arc::new(
        seq_connect_at(&runtime.join("jetty").join("keeper.sock")).expect("connect the keeper"),
    );
    let test = std::sync::Arc::new(seq_connect_at(Path::new(&relay)).expect("connect the test"));
    let (from_keeper, to_test) = (std::sync::Arc::clone(&keeper), std::sync::Arc::clone(&test));
    std::thread::spawn(move || {
        relay_packets(&from_keeper, &to_test);
        std::process::exit(0);
    });
    relay_packets(&test, &keeper);
    std::process::exit(0);
}

/// Sends on `to` every packet read from `from`, with its descriptors, until either fails or `from` closes.
fn relay_packets(from: &SeqStream, to: &SeqStream) {
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    while let Ok((n, fds)) = recv_with_fds(from, &mut buf, SCM_MAX_FD) {
        if n == 0 && fds.is_empty() {
            return;
        }
        let borrowed: Vec<_> = fds.iter().map(AsFd::as_fd).collect();
        if send_with_fds(to, &buf[..n], &borrowed).is_err() {
            return;
        }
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

/// The keeper pairs a new server with the running one over real sockets: the old server gets `HandoffRequested`
/// with the new client's path and one end of a channel, the new server gets the other end, and what one sends
/// there the other receives. The new server's result reaches the starter that started it.
#[test]
fn takeover_pairs_the_new_server_with_the_current_one() {
    let sandbox = Sandbox::new();
    let _keeper = sandbox.running_keeper();
    let (first, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME);
    let (old_pid, old) = sandbox.stand_in(&first, "old");
    let (second, answer) = sandbox.hello(Role::Starter);
    assert_eq!(answer, WELCOME);
    let (new_pid, new) = sandbox.stand_in(&second, "new");

    // Each server's `ServerInfo` came on its own connection, so a listing may come before it: listed again until
    // both have said it.
    let deadline = Instant::now() + LIVENESS;
    let listed = loop {
        send(&second, &ToKeeper::ListServers);
        let listed: Vec<_> = std::iter::from_fn(|| recv(&second))
            .take_while(|m| *m != FromKeeper::ServersDone)
            .collect();
        let said = |m: &FromKeeper| {
            matches!(
                m,
                FromKeeper::Server {
                    takeover_proto: 1,
                    ..
                }
            )
        };
        if listed.iter().all(said) || Instant::now() >= deadline {
            break listed;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        listed,
        [
            FromKeeper::Server {
                pid: old_pid,
                takeover_proto: 1,
                build: "old".into()
            },
            FromKeeper::Server {
                pid: new_pid,
                takeover_proto: 1,
                build: "new".into()
            }
        ],
        "{}",
        sandbox.log()
    );

    send(
        &new,
        &ToKeeper::TakeOver {
            client: b"/opt/new/jetty".to_vec(),
        },
    );
    let (requested, old_end) = recv_with(&old).expect("the old server is asked");
    assert_eq!(
        requested,
        FromKeeper::HandoffRequested {
            client: b"/opt/new/jetty".to_vec()
        },
        "{}",
        sandbox.log()
    );
    let (channel, new_end) = recv_with(&new).expect("the new server is answered");
    assert_eq!(
        channel,
        FromKeeper::HandoffChannel { old: old_pid },
        "the new server learns whom it takes over from"
    );
    let [old_end]: [OwnedFd; 1] = old_end.try_into().expect("one descriptor");
    let [new_end]: [OwnedFd; 1] = new_end.try_into().expect("one descriptor");
    let (old_end, new_end) = (SeqStream::from(old_end), SeqStream::from(new_end));
    send_with_fds(&new_end, b"hello", &[]).expect("send");
    assert!(wait_readable(&old_end, Some(LIVENESS)).expect("poll"));
    let mut buf = [0u8; 8];
    let (n, _) = recv_with_fds(&old_end, &mut buf, 0).expect("receive");
    assert_eq!(&buf[..n], b"hello");

    // The new server names the old one as the channel did: the keeper takes it (no terminal is held here).
    send(&new, &ToKeeper::TakeTerminals { from: old_pid });
    assert_eq!(
        recv(&new),
        Some(FromKeeper::OrphansDone),
        "{}",
        sandbox.log()
    );

    send(
        &new,
        &ToKeeper::TakeOverResult {
            ok: true,
            text: "upgraded".into(),
        },
    );
    assert_eq!(
        recv(&second),
        Some(FromKeeper::TakeOverDone {
            ok: true,
            text: "upgraded".into()
        }),
        "{}",
        sandbox.log()
    );
}
