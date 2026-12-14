//! What the upgrade tests share (ADR-0037): the starter a newer window runs (`jetty-server --take-over`), the
//! server answering on the sandbox's socket, a guard that kills what the sandbox's keeper started, and [`Window`], a
//! protocol client that attaches, types, and keeps each terminal's screen and modes from the updates it reads.
//!
//! Everything runs in the sandbox `support` makes: the keeper and the servers can never reach the user's own. The
//! tests' build has `takeover-faults`, so `JETTY_TAKEOVER_FAIL` makes a new server give up at a stage.

use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use jetty_platform::{ProcessHandle, Signal, connect_at, peer_pid};

use super::{Stray, keeper_log, keeper_pid, server_command};

pub mod window;

use window::Window;

/// How long each step waits.
pub const LIVENESS: Duration = Duration::from_secs(20);

/// How long a window that may start no server waits for one to answer: jetty-ui's `AWAIT_SERVER`.
pub const AWAIT_SERVER: Duration = Duration::from_secs(20);

/// The server socket in the sandbox's runtime folder.
pub fn socket(runtime: &Path) -> PathBuf {
    runtime.join("jetty").join("server.sock")
}

/// The server's log in the sandbox `tmp`.
pub fn server_log(tmp: &Path) -> String {
    std::fs::read_to_string(tmp.join("state").join("jetty").join("server.log")).unwrap_or_default()
}

/// Every log, for a failure message.
pub fn logs(tmp: &Path) -> String {
    format!("server.log:\n{}\n{}", server_log(tmp), keeper_log(tmp))
}

/// Runs `jetty-server --take-over` in the sandbox, `env` added, and waits for it.
pub fn starter(tmp: &Path, runtime: &Path, env: &[(&str, &str)]) -> Output {
    server_command(tmp, runtime)
        .arg("--take-over")
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run the starter")
}

/// The line the starter printed.
pub fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The takeover protocol the keeper in `runtime` lists for server `pid`, asked as a window asks (`ListServers`);
/// `None` until that server has said it (`ServerInfo`). Each answer within [`LIVENESS`].
pub fn listed_takeover_proto(runtime: &Path, pid: u32) -> Option<u32> {
    listed_servers(runtime)
        .into_iter()
        .find(|s| s.pid == pid && !s.build.is_empty())
        .map(|s| s.takeover_proto)
}

/// A server as the keeper lists it.
#[derive(Debug, PartialEq, Eq)]
pub struct Listed {
    /// Its pid.
    pub pid: u32,
    /// The takeover protocol it said it speaks; 0 when it cannot hand itself over or has said nothing yet.
    pub takeover_proto: u32,
    /// Its build; empty until it has said it (`ServerInfo`).
    pub build: String,
}

/// Every server the keeper in `runtime` lists, asked as a window asks (`ListServers`). Each answer within
/// [`LIVENESS`].
pub fn listed_servers(runtime: &Path) -> Vec<Listed> {
    use jetty_platform::{
        keeper_socket_in, recv_with_fds, send_with_fds, seq_connect_at, wait_readable,
    };
    use jetty_protocol::keeper::{
        FromKeeper, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
    };
    let stream =
        seq_connect_at(&keeper_socket_in(&runtime.join("jetty"))).expect("connect to the keeper");
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let mut recv = || -> FromKeeper {
        assert!(
            wait_readable(&stream, Some(LIVENESS)).expect("wait"),
            "no answer"
        );
        let (n, _) = recv_with_fds(&stream, &mut buf, 0).expect("receive");
        decode(&buf[..n]).expect("decode")
    };
    let send = |msg: &ToKeeper| {
        send_with_fds(&stream, &encode(msg).expect("encode"), &[]).expect("send");
    };
    send(&ToKeeper::Hello {
        proto: KEEPER_PROTO,
        role: Role::Starter,
    });
    assert!(matches!(recv(), FromKeeper::Welcome { .. }));
    send(&ToKeeper::ListServers);
    let mut listed = Vec::new();
    loop {
        match recv() {
            FromKeeper::Server {
                pid,
                takeover_proto,
                build,
            } => listed.push(Listed {
                pid,
                takeover_proto,
                build,
            }),
            FromKeeper::ServersDone => return listed,
            other => panic!("the servers' list answered {other:?}"),
        }
    }
}

/// Runs the starter and checks that the new server took over `terminals` terminal(s).
pub fn upgrade(tmp: &Path, runtime: &Path, terminals: usize) {
    let out = starter(tmp, runtime, &[]);
    assert_eq!(out.status.code(), Some(0), "{}{}", stdout(&out), logs(tmp));
    assert!(
        stdout(&out).contains(&format!("took over {terminals} terminal")),
        "{}",
        stdout(&out)
    );
}

/// The server answering on `runtime`'s socket, held as a stray, and its pid; `except` is one that must not be it.
pub fn server_at(runtime: &Path, except: Option<u32>) -> (u32, Stray) {
    let deadline = Instant::now() + LIVENESS;
    loop {
        let pid = connect_at(&socket(runtime))
            .ok()
            .and_then(|s| peer_pid(&s))
            .filter(|pid| Some(*pid) != except);
        if let Some(pid) = pid
            && let Some(server) = Stray::open(pid, "jetty-server")
        {
            return (pid, server);
        }
        assert!(
            Instant::now() < deadline,
            "no server answers; {}",
            logs(runtime.parent().expect("tmp"))
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// Process `pid`'s command line, its arguments joined by spaces.
pub fn cmdline(pid: u32) -> String {
    std::fs::read(format!("/proc/{pid}/cmdline")).map_or_else(
        |_| String::new(),
        |b| String::from_utf8_lossy(&b).replace('\0', " "),
    )
}

/// The guard of a sandbox: created before anything starts in it, it kills, when dropped, everything the sandbox
/// caused, even after a test failed halfway through its setup. First the keeper, so that it restarts nothing, then
/// every process left whose environment names the sandbox: the servers, their shells and those shells' programs, even
/// once their parent is gone. Only the sandbox's own commands set its state folder (`server_command`), and every
/// process they start inherits it, so no other process matches.
pub struct Cleanup {
    tmp: PathBuf,
    /// The sandbox's keeper, once a test asked for it.
    keeper: Option<Stray>,
}

impl Cleanup {
    /// The guard of the sandbox `tmp`.
    pub fn new(tmp: &Path) -> Self {
        Self {
            tmp: tmp.to_path_buf(),
            keeper: None,
        }
    }

    /// The keeper the sandbox started (from its log), held by the guard.
    pub fn keeper(&mut self) -> &Stray {
        if self.keeper.is_none() {
            self.keeper = keeper_pid(&self.tmp).and_then(|pid| Stray::open(pid, "jetty-keeper"));
        }
        self.keeper.as_ref().expect("the keeper runs")
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let keeper = self
            .keeper
            .take()
            .or_else(|| keeper_pid(&self.tmp).and_then(|pid| Stray::open(pid, "jetty-keeper")));
        if let Some(keeper) = keeper {
            keeper.kill(LIVENESS);
        }
        sweep(&self.tmp);
    }
}

/// Kills every process left whose environment names the sandbox `tmp`, until none is left or [`LIVENESS`] passes.
fn sweep(tmp: &Path) {
    let marker = format!("XDG_STATE_HOME={}", tmp.join("state").display());
    let deadline = Instant::now() + LIVENESS;
    loop {
        let left = sandboxed(&marker);
        if left.is_empty() || Instant::now() >= deadline {
            return;
        }
        for p in &left {
            let _ = p.send_signal(Signal::Kill);
        }
        for p in &left {
            let _ = p.wait_exit(Duration::from_secs(1));
        }
    }
}

/// Every running process but this one whose environment holds `marker`, each opened by pidfd before its environment
/// is read, so the pid cannot name another process by then.
fn sandboxed(marker: &str) -> Vec<ProcessHandle> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let own = std::process::id();
    dir.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| *pid != own)
        .filter_map(|pid| {
            let handle = ProcessHandle::open(pid).ok()?;
            let environ = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
            let ours = environ.split(|b| *b == 0).any(|v| v == marker.as_bytes());
            (ours && !handle.has_exited()).then_some(handle)
        })
        .collect()
}

/// Writes the sandbox's config: terminals run `/bin/sh`.
pub fn config(tmp: &Path) {
    let config = tmp.join("config").join("jetty");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::write(config.join("config.toml"), "shell = [\"/bin/sh\"]\n").expect("config.toml");
}

/// Starts a server the usual way (through the keeper) in the sandbox, with a window on it: the old server. The
/// sandbox's guard comes first, made before anything starts, so a failure from then on leaves nothing running.
pub fn old_server(tmp: &Path, runtime: &Path) -> (Cleanup, u32, Stray, Window) {
    old_server_with(tmp, runtime, &[])
}

/// [`old_server`], with `env` added to the start's environment (the keeper and the server it starts inherit it).
pub fn old_server_with(
    tmp: &Path,
    runtime: &Path,
    env: &[(&str, &str)],
) -> (Cleanup, u32, Stray, Window) {
    let sandbox = Cleanup::new(tmp);
    config(tmp);
    let out = server_command(tmp, runtime)
        .envs(env.iter().copied())
        .stderr(Stdio::piped())
        .output()
        .expect("run jetty-server");
    assert!(
        out.status.success(),
        "the old server did not start; {}",
        logs(tmp)
    );
    let (pid, server) = server_at(runtime, None);
    let window = Window::attach(runtime);
    (sandbox, pid, server, window)
}

/// Waits until the file at `path` holds `want`, and fails naming `what` if it does not within [`LIVENESS`].
pub fn wait_file(path: &Path, want: &str, what: &str, tmp: &Path) {
    let deadline = Instant::now() + LIVENESS;
    loop {
        if std::fs::read_to_string(path).is_ok_and(|got| got == want) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: no {want:?} in {}; {}",
            path.display(),
            logs(tmp)
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// Waits until the server's log holds `line`, and fails naming `what` if it does not within [`LIVENESS`].
pub fn wait_log(tmp: &Path, line: &str, what: &str) {
    let deadline = Instant::now() + LIVENESS;
    while !server_log(tmp).contains(line) {
        assert!(
            Instant::now() < deadline,
            "{what}: no {line:?} logged; {}",
            logs(tmp)
        );
        thread::sleep(Duration::from_millis(20));
    }
}
