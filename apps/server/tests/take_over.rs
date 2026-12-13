//! An upgrade between two servers of this build, through the keeper (ADR-0037): `jetty-server --take-over` (the
//! starter a newer window runs) has the keeper start a server that takes over from the running one, and says how
//! it went in its exit code and one line on stdout: 0 took over, 75 another upgrade is in progress, 1 it did not
//! happen. A `--take-over` server with nothing to take over from starts as a plain server.
//!
//! Sandboxed (see `support`): the keeper and the servers can never reach the user's own. Built with
//! `takeover-faults` (the tests' build), so `JETTY_TAKEOVER_FAIL` makes the new server give up at a stage.
#![allow(clippy::expect_used)]

mod support;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};
use jetty_platform::{Stream, connect_at, peer_pid};
use jetty_protocol::{
    AttachTo, ClientMsg, FrameReader, LayoutNode, PROTO_VERSION, ServerMsg, TerminalId, WireText,
    write_client_msg,
};
use support::{Stray, keeper_log, keeper_pid, require_keeper, runtime_dir, server_command};

/// How long each step waits.
const LIVENESS: Duration = Duration::from_secs(20);

/// The server socket in the sandbox's runtime folder.
fn socket(runtime: &Path) -> PathBuf {
    runtime.join("jetty").join("server.sock")
}

/// The server's log in the sandbox `tmp`.
fn server_log(tmp: &Path) -> String {
    std::fs::read_to_string(tmp.join("state").join("jetty").join("server.log")).unwrap_or_default()
}

/// Every log, for a failure message.
fn logs(tmp: &Path) -> String {
    format!("server.log:\n{}\n{}", server_log(tmp), keeper_log(tmp))
}

/// Runs `jetty-server --take-over` in the sandbox, `env` added, and waits for it.
fn starter(tmp: &Path, runtime: &Path, env: &[(&str, &str)]) -> Output {
    server_command(tmp, runtime)
        .arg("--take-over")
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run the starter")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The server answering on `runtime`'s socket, held as a stray, and its pid; `except` is one that must not be it.
fn server_at(runtime: &Path, except: Option<u32>) -> (u32, Stray) {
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
fn cmdline(pid: u32) -> String {
    std::fs::read(format!("/proc/{pid}/cmdline")).map_or_else(
        |_| String::new(),
        |b| String::from_utf8_lossy(&b).replace('\0', " "),
    )
}

/// The keeper the sandbox `tmp` started, held as a stray.
fn keeper(tmp: &Path) -> Stray {
    keeper_pid(tmp)
        .and_then(|pid| Stray::open(pid, "jetty-keeper"))
        .expect("the keeper runs")
}

/// Process `pid`'s parent, from `/proc/<pid>/stat` (its fourth field, after the parenthesised name).
fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// The children of `parent` and their names, from `/proc`.
fn children_of(parent: u32) -> Vec<(u32, String)> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
            (parent_of(pid)? == parent).then(|| (pid, comm.trim_end().to_owned()))
        })
        .collect()
}

/// Kills, when dropped, every process the sandbox's keeper parents (the servers), then the keeper: a test that fails
/// before it holds a server leaves nothing running. Made after the keeper's handle, so it drops first.
struct Cleanup(PathBuf);

impl Drop for Cleanup {
    fn drop(&mut self) {
        let Some((pid, keeper)) =
            keeper_pid(&self.0).and_then(|pid| Some((pid, Stray::open(pid, "jetty-keeper")?)))
        else {
            return;
        };
        // Opened while the keeper still runs, so none of these pids can name another process yet.
        let children: Vec<Stray> = children_of(pid)
            .into_iter()
            .filter_map(|(pid, name)| Stray::open(pid, &name))
            .collect();
        keeper.kill(LIVENESS);
        drop(children);
    }
}

/// Writes the sandbox's config: terminals run `/bin/sh`.
fn config(tmp: &Path) {
    let config = tmp.join("config").join("jetty");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::write(config.join("config.toml"), "shell = [\"/bin/sh\"]\n").expect("config.toml");
}

/// A window on a server: its messages, read on a thread.
struct Window {
    stream: Arc<Stream>,
    msgs: Receiver<ServerMsg>,
    /// The terminal of the first tab it was shown.
    first: TerminalId,
    /// The sandbox, for the logs.
    tmp: PathBuf,
}

struct Shared(Arc<Stream>);

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Window {
    /// Attaches to the default workspace of the server at `runtime`, and waits until it shows a tab.
    fn attach(runtime: &Path) -> Self {
        let mut window = Self::connect(runtime);
        let shown = window.wait(
            "a workspace with a tab",
            |m| matches!(m, ServerMsg::Workspace(w) if !w.tabs.is_empty()),
        );
        if let ServerMsg::Workspace(view) = shown {
            window.first = view.tabs[0]
                .layout
                .nodes
                .iter()
                .find_map(|n| match n {
                    LayoutNode::Leaf(t) => Some(*t),
                    LayoutNode::Split { .. } => None,
                })
                .expect("a tab has a terminal");
        }
        window
    }

    /// Connects to the server at `runtime` and attaches to its default workspace.
    fn connect(runtime: &Path) -> Self {
        let stream = Arc::new(connect_at(&socket(runtime)).expect("connect"));
        let (tx, msgs) = unbounded();
        let mut reader = FrameReader::new(Shared(Arc::clone(&stream)));
        thread::spawn(move || {
            while let Ok(Some(msg)) = reader.read_msg::<ServerMsg>() {
                if tx.send(msg).is_err() {
                    return;
                }
            }
        });
        let window = Self {
            stream,
            msgs,
            first: TerminalId(0),
            tmp: runtime.parent().expect("the sandbox").to_path_buf(),
        };
        window.send(&ClientMsg::Hello {
            proto: PROTO_VERSION,
            client_version: "test".into(),
        });
        window.send(&ClientMsg::Attach {
            to: AttachTo::Default,
            launch: None,
            env: Box::default(),
        });
        window
    }

    /// The pid of the shell in the first tab: it writes it to `<sandbox>/<name>`.
    fn shell_pid(&self, name: &str) -> u32 {
        let file = self.tmp.join(name);
        self.send(&ClientMsg::Text {
            term: self.first,
            text: WireText::cut(format!("echo $$ > '{}'\r", file.display())),
        });
        let deadline = Instant::now() + LIVENESS;
        loop {
            let pid = std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| t.strip_suffix('\n')?.trim().parse().ok());
            if let Some(pid) = pid {
                return pid;
            }
            assert!(
                Instant::now() < deadline,
                "no pid in {}; {}",
                file.display(),
                self.log()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Every log, for a failure message.
    fn log(&self) -> String {
        logs(&self.tmp)
    }

    fn send(&self, msg: &ClientMsg) {
        write_client_msg(&mut &*self.stream, msg).expect("send");
    }

    /// Reads until a message satisfies `pred`, and returns it.
    fn wait(&self, what: &str, mut pred: impl FnMut(&ServerMsg) -> bool) -> ServerMsg {
        let deadline = Instant::now() + LIVENESS;
        loop {
            match self.msgs.recv_deadline(deadline) {
                Ok(m) if pred(&m) => return m,
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => panic!("no {what} within {LIVENESS:?}"),
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("the connection closed before {what}; {}", self.log())
                }
            }
        }
    }
}

/// Starts a server the usual way (through the keeper) in the sandbox, with a window on it: the old server.
fn old_server(tmp: &Path, runtime: &Path) -> (u32, Stray, Window) {
    config(tmp);
    let out = server_command(tmp, runtime)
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
    (pid, server, window)
}

/// A `--take-over` server with nothing to take over from (no server runs, as when the keeper restarts a crashed
/// server that was started with `--take-over`) starts as a plain server: the starter is told the upgrade did not
/// happen, and the server serves on.
#[test]
fn a_take_over_with_nothing_to_take_over_from_starts_a_plain_server() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let out = starter(tmp.path(), &runtime, &[]);
    let keeper = keeper(tmp.path());
    // After the keeper's handle, so it drops first, while the keeper still runs.
    let _cleanup = Cleanup(tmp.path().to_path_buf());
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}{}",
        stdout(&out),
        logs(tmp.path())
    );
    assert!(
        stdout(&out).contains("no running server"),
        "{}",
        stdout(&out)
    );
    let (pid, server) = server_at(&runtime, None);
    assert!(cmdline(pid).contains("--take-over"), "{}", cmdline(pid));
    assert!(
        server_log(tmp.path()).contains("nothing to take over from; starting as a plain server"),
        "{}",
        logs(tmp.path())
    );
    let _window = Window::attach(&runtime);
    assert!(server.stop(LIVENESS), "the server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// An upgrade between two servers of this build: the new server takes the old one's terminal over, the old one's
/// window is told to relaunch, the old server exits, and the new one serves on the socket.
#[test]
fn an_upgrade_takes_the_old_servers_terminal_over() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (old_pid, old, window) = old_server(tmp.path(), &runtime);
    let keeper = keeper(tmp.path());
    // After the keeper's handle, so it drops first, while the keeper still runs.
    let _cleanup = Cleanup(tmp.path().to_path_buf());
    let term = window.first;
    let shell_pid = window.shell_pid("before");
    let shell = Stray::open(shell_pid, "sh").expect("the tab's shell runs");

    let out = starter(tmp.path(), &runtime, &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}{}",
        stdout(&out),
        logs(tmp.path())
    );
    assert!(
        stdout(&out).contains("took over 1 terminal"),
        "{}",
        stdout(&out)
    );
    window.wait("Relaunch", |m| matches!(m, ServerMsg::Relaunch { .. }));
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );
    let (new_pid, new) = server_at(&runtime, Some(old_pid));
    assert!(
        cmdline(new_pid).contains("--take-over"),
        "{}",
        cmdline(new_pid)
    );
    // The same terminal, running the same program: not a fresh shell under its id.
    let window = Window::attach(&runtime);
    assert_eq!(window.first, term, "the terminal kept its id");
    assert!(!shell.has_exited(), "the shell ended in the upgrade");
    assert_eq!(
        window.shell_pid("after"),
        shell_pid,
        "the new server's terminal runs the shell from before the upgrade"
    );
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// With `JETTY_TAKEOVER_FAIL` the new server gives up at each stage in turn: each time the starter says so, the old
/// server's window is told the upgrade did not happen, and the old server serves on.
#[test]
fn an_abort_at_each_stage_leaves_the_old_server_serving() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (old_pid, old, window) = old_server(tmp.path(), &runtime);
    let keeper = keeper(tmp.path());
    // After the keeper's handle, so it drops first, while the keeper still runs.
    let _cleanup = Cleanup(tmp.path().to_path_buf());
    for stage in ["hello", "state", "terminals", "restore", "ready"] {
        let out = starter(tmp.path(), &runtime, &[("JETTY_TAKEOVER_FAIL", stage)]);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{stage}: {}{}",
            stdout(&out),
            logs(tmp.path())
        );
        assert!(
            stdout(&out).contains(&format!("injected at {stage}")),
            "{stage}: {}",
            stdout(&out)
        );
        window.wait("UpgradeAborted", |m| {
            matches!(m, ServerMsg::UpgradeAborted { .. })
        });
        assert!(!old.has_exited(), "{stage}: the old server exited");
        let answering = connect_at(&socket(&runtime))
            .ok()
            .and_then(|s| peer_pid(&s));
        assert_eq!(answering, Some(old_pid), "{stage}: another server answers");
    }
    assert!(old.stop(LIVENESS), "the old server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}
