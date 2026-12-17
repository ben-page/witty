//! What the keeper's process tests share: a sandbox to run a keeper in, and the packets to and from it.

use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use witty_platform::{
    SeqStream, own_euid, recv_with_fds, send_with_fds, seq_connect_at, seq_listen_at, wait_readable,
};
use witty_protocol::keeper::{
    FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
};

/// How long each step waits.
pub const LIVENESS: Duration = Duration::from_secs(12);

/// A child process killed and reaped on drop, so a test that panics leaves nothing running.
pub struct ChildGuard(pub Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A sandbox: a private runtime directory and the state and home directories, under one temp dir.
pub struct Sandbox {
    pub tmp: tempfile::TempDir,
    pub runtime: PathBuf,
}

impl Sandbox {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let runtime = tmp.path().join("run");
        std::fs::create_dir(&runtime).expect("runtime dir");
        std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700))
            .expect("chmod runtime dir");
        Self { tmp, runtime }
    }

    pub fn path(&self) -> &Path {
        self.tmp.path()
    }

    pub fn socket(&self) -> PathBuf {
        self.runtime.join("witty").join("keeper.sock")
    }

    /// Starts `witty-keeper` in the sandbox.
    pub fn keeper(&self) -> ChildGuard {
        Command::new(env!("CARGO_BIN_EXE_witty-keeper"))
            .env("XDG_RUNTIME_DIR", &self.runtime)
            .env("XDG_STATE_HOME", self.path().join("state"))
            .env("HOME", self.path())
            .env_remove("WITTY_LOG")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(ChildGuard)
            .expect("spawn witty-keeper")
    }

    /// Starts a keeper and waits for its socket.
    pub fn running_keeper(&self) -> ChildGuard {
        let mut keeper = self.keeper();
        self.wait_listening(&mut keeper);
        keeper
    }

    /// Waits for `keeper`'s socket, failing if it exits first or after [`LIVENESS`].
    pub fn wait_listening(&self, keeper: &mut ChildGuard) {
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
    }

    /// The keeper's log, for failure messages.
    pub fn log(&self) -> String {
        let path = self.path().join("state").join("witty").join("keeper.log");
        format!(
            "keeper.log:\n{}",
            std::fs::read_to_string(path).unwrap_or_default()
        )
    }

    /// Starter `starter` has the keeper start a stand-in server (this binary's [`stand_in_server`]) that says
    /// `Hello` as a server and `ServerInfo` with `build`: its pid and its keeper connection, through the relay.
    pub fn stand_in(&self, starter: &SeqStream, build: &str) -> (u32, SeqStream) {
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
                    (b"WITTY_TEST_RELAY".to_vec(), bytes(relay.as_os_str())),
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
    pub fn hello(&self, role: Role) -> (SeqStream, Option<FromKeeper>) {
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

pub fn send(s: &SeqStream, msg: &ToKeeper) {
    send_with_fds(s, &encode(msg).expect("encode"), &[]).expect("send");
}

/// The next message, or `None` once the keeper closed the connection; fails after [`LIVENESS`].
pub fn recv(s: &SeqStream) -> Option<FromKeeper> {
    recv_with(s).map(|(msg, _)| msg)
}

pub fn recv_with(s: &SeqStream) -> Option<(FromKeeper, Vec<OwnedFd>)> {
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
pub fn exit_of(child: &mut ChildGuard, what: &str) -> ExitStatus {
    exit_within(child, LIVENESS, what)
}

/// Waits for `child` to exit, failing after `wait`.
pub fn exit_within(child: &mut ChildGuard, wait: Duration, what: &str) -> ExitStatus {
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
pub const STAND_IN: &str = "stand_in_server";

/// The answer to a `Hello` in our protocol.
pub const WELCOME: Option<FromKeeper> = Some(FromKeeper::Welcome {
    proto: KEEPER_PROTO,
});
