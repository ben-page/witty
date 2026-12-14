//! What the upgrade tests share (ADR-0037): the starter a newer window runs (`jetty-server --take-over`), the
//! server answering on the sandbox's socket, a guard that kills what the sandbox's keeper started, and [`Window`], a
//! protocol client that attaches, types, and keeps each terminal's screen and modes from the updates it reads.
//!
//! Everything runs in the sandbox `support` makes: the keeper and the servers can never reach the user's own. The
//! tests' build has `takeover-faults`, so `JETTY_TAKEOVER_FAIL` makes a new server give up at a stage.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};
use jetty_platform::{PlatformError, ProcessHandle, Signal, Stream, connect_at, peer_pid};
use jetty_protocol::{
    AttachTo, ClientMsg, FrameReader, LayoutNode, Modes, PROTO_VERSION, ServerMsg, TermUpdate,
    TerminalId, WireText, WorkspaceId, write_client_msg,
};

use super::{Stray, keeper_log, keeper_pid, server_command};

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

/// The tries of [`Window::reconnect`] that reached no server that answers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Missed {
    /// Nothing listened on the socket (refused, or no socket file).
    pub refused: usize,
    /// The connection was cut before `Welcome`.
    pub cut: usize,
}

/// A terminal's screen as a window last saw it: each viewport row's text (trailing blanks trimmed) and the modes.
#[derive(Clone, Debug, Default)]
pub struct Screen {
    /// The rows, top first.
    pub rows: Vec<String>,
    /// The terminal's modes.
    pub modes: Modes,
}

impl Screen {
    /// Applies update `u`: a full one (or one of another height) replaces every row.
    fn apply(&mut self, u: &TermUpdate) {
        let rows = usize::from(u.rows);
        if u.full || self.rows.len() != rows {
            self.rows = vec![String::new(); rows];
        }
        for row in &u.changed {
            if let Some(slot) = self.rows.get_mut(usize::from(row.index)) {
                *slot = row.runs.iter().map(|r| r.text.as_str()).collect();
                slot.truncate(slot.trim_end().len());
            }
        }
        self.modes = u.modes;
    }

    /// Every row, one per line, for a failure message.
    pub fn text(&self) -> String {
        self.rows.join("\n")
    }
}

/// A window on a server: its messages, read on a thread, and what it saw of each terminal and its workspace.
pub struct Window {
    stream: Arc<Stream>,
    msgs: Receiver<ServerMsg>,
    /// The terminal of the first tab it was shown.
    pub first: TerminalId,
    /// The workspace it was shown last.
    pub workspace: Option<WorkspaceId>,
    /// Each terminal's screen, from the updates read so far.
    screens: RefCell<HashMap<TerminalId, Screen>>,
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
    pub fn attach(runtime: &Path) -> Self {
        Self::attach_to(runtime, AttachTo::Default)
    }

    /// Attaches to `to` on the server at `runtime`, and waits until it shows a workspace with a tab.
    pub fn attach_to(runtime: &Path, to: AttachTo) -> Self {
        let mut window = Self::connect(runtime, to);
        let shown = window.wait(
            "a workspace with a tab",
            |m| matches!(m, ServerMsg::Workspace(w) if !w.tabs.is_empty()),
        );
        if let ServerMsg::Workspace(view) = shown {
            window.workspace = Some(view.id);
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

    /// Attaches to the workspace `before` showed on the server at `runtime`, as a window relaunched after an upgrade
    /// does (`--attach-workspace`; after an upgrade that kept the layout, a plain attach waits for it), and waits until
    /// it shows a tab.
    pub fn return_to(runtime: &Path, before: &Window) -> Self {
        let shown = before.workspace.expect("the window showed a workspace");
        Self::attach_to(runtime, AttachTo::Workspace(shown))
    }

    /// Connects to the server at `runtime` and attaches to `to`.
    pub fn connect(runtime: &Path, to: AttachTo) -> Self {
        Self::on(connect_at(&socket(runtime)).expect("connect"), runtime, to)
    }

    /// A relaunched window's first connect, as jetty-ui makes it after an upgrade: it connects to the server at
    /// `runtime` at once, attaching to `to`, and starts no server (`ServerStart::Never`). A connect that finds
    /// nothing listening (refused, or no socket file) is tried again, for at most [`AWAIT_SERVER`]. A connection cut
    /// before `Welcome` (one that waited in the queue of a server that handed over, cut when it exited) is tried
    /// again once, as jetty-ui's `take_end` does; a second such cut fails the test. Returns the window, the pid of
    /// the server that welcomed it, and the tries that missed.
    pub fn reconnect(runtime: &Path, to: &AttachTo) -> (Self, u32, Missed) {
        let deadline = Instant::now() + AWAIT_SERVER;
        let mut missed = Missed::default();
        loop {
            match connect_at(&socket(runtime)) {
                Ok(stream) => {
                    let window = Self::on(stream, runtime, to.clone());
                    match window.msgs.recv_deadline(deadline) {
                        Ok(ServerMsg::Welcome { .. }) => {
                            let pid = peer_pid(&window.stream).expect("the server's pid");
                            return (window, pid, missed);
                        }
                        Ok(other) => panic!("the server answered Hello with {other:?}"),
                        Err(RecvTimeoutError::Disconnected) => {
                            missed.cut += 1;
                            assert!(
                                missed.cut <= 1,
                                "cut before Welcome twice: jetty-ui tries such a cut again once only; {}",
                                logs(runtime.parent().expect("the sandbox"))
                            );
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                }
                Err(PlatformError::Io { source, .. })
                    if matches!(
                        source.kind(),
                        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
                    ) =>
                {
                    missed.refused += 1;
                }
                Err(e) => panic!("connect: {e}"),
            }
            assert!(
                Instant::now() < deadline,
                "no server answered within {AWAIT_SERVER:?}; {}",
                logs(runtime.parent().expect("the sandbox"))
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// A window on `stream`, connected to the server at `runtime`, that attaches to `to`.
    fn on(stream: Stream, runtime: &Path, to: AttachTo) -> Self {
        let stream = Arc::new(stream);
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
            workspace: None,
            screens: RefCell::default(),
            tmp: runtime.parent().expect("the sandbox").to_path_buf(),
        };
        window.send(&ClientMsg::Hello {
            proto: PROTO_VERSION,
            client_version: "test".into(),
        });
        window.send(&ClientMsg::Attach {
            to,
            launch: None,
            env: Box::default(),
        });
        window
    }

    /// Types `line` and Enter into the first tab's terminal.
    pub fn type_line(&self, line: &str) {
        self.type_into(self.first, line);
    }

    /// Types `line` and Enter into terminal `term`.
    pub fn type_into(&self, term: TerminalId, line: &str) {
        self.send(&ClientMsg::Text {
            term,
            text: WireText::cut(format!("{line}\r")),
        });
    }

    /// The pid of the shell in the first tab: it writes it to `<sandbox>/<name>`.
    pub fn shell_pid(&self, name: &str) -> u32 {
        let file = self.tmp.join(name);
        self.type_line(&format!("echo $$ > '{}'", file.display()));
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
    pub fn log(&self) -> String {
        logs(&self.tmp)
    }

    /// Sends `msg`.
    pub fn send(&self, msg: &ClientMsg) {
        write_client_msg(&mut &*self.stream, msg).expect("send");
    }

    /// Reads until a message satisfies `pred`, and returns it. Every message read on the way is taken in: each
    /// update is acknowledged (so the server keeps sending them) and applied to its terminal's screen, and each
    /// workspace view names the window's workspace.
    pub fn wait(&self, what: &str, mut pred: impl FnMut(&ServerMsg) -> bool) -> ServerMsg {
        let deadline = Instant::now() + LIVENESS;
        loop {
            match self.msgs.recv_deadline(deadline) {
                Ok(m) => {
                    self.take_in(&m);
                    if pred(&m) {
                        return m;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    panic!("no {what} within {LIVENESS:?}; {}", self.log())
                }
                Err(RecvTimeoutError::Disconnected) => {
                    panic!("the connection closed before {what}; {}", self.log())
                }
            }
        }
    }

    fn take_in(&self, m: &ServerMsg) {
        if let ServerMsg::TermUpdate(u) = m {
            // A window the server has closed (after `Relaunch`) may still be reading what came before.
            let ack = ClientMsg::FrameDone {
                seq: u.seq,
                draw_ms: 1.0,
            };
            let _ = write_client_msg(&mut &*self.stream, &ack);
            self.screens
                .borrow_mut()
                .entry(u.term)
                .or_default()
                .apply(u);
        }
    }

    /// Every message read for `wait` from now, each taken in as [`wait`](Self::wait) takes it in; fewer if the
    /// connection closes.
    pub fn read_for(&self, wait: Duration) -> Vec<ServerMsg> {
        let deadline = Instant::now() + wait;
        let mut got = Vec::new();
        while let Ok(m) = self.msgs.recv_deadline(deadline) {
            self.take_in(&m);
            got.push(m);
        }
        got
    }

    /// Terminal `term`'s screen as read so far.
    pub fn screen(&self, term: TerminalId) -> Screen {
        self.screens
            .borrow()
            .get(&term)
            .cloned()
            .unwrap_or_default()
    }

    /// Reads until terminal `term`'s screen satisfies `pred` (now, or after an update), and returns it.
    pub fn wait_screen(
        &self,
        term: TerminalId,
        what: &str,
        mut pred: impl FnMut(&Screen) -> bool,
    ) -> Screen {
        if pred(&self.screen(term)) {
            return self.screen(term);
        }
        let what = format!("{what} (the screen so far:\n{})", self.screen(term).text());
        self.wait(&what, |m| {
            matches!(m, ServerMsg::TermUpdate(u) if u.term == term) && pred(&self.screen(term))
        });
        self.screen(term)
    }

    /// Reads until terminal `term`'s next update, and returns it with the screen after it.
    pub fn next_update(&self, term: TerminalId, what: &str) -> (TermUpdate, Screen) {
        match self.wait(
            what,
            |m| matches!(m, ServerMsg::TermUpdate(u) if u.term == term),
        ) {
            ServerMsg::TermUpdate(u) => (u, self.screen(term)),
            _ => unreachable!("the predicate picked an update"),
        }
    }
}
