//! What the keeper tests (`keeper`, `crash`, `orphans`, `memory_kill`) share: a server started through the keeper, by
//! hand or in a systemd unit of its own ([`systemd`](super::systemd)), the protocol by hand as a window, and the
//! `/proc` and polling helpers they check with.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};
use witty_persist::decode_layout;
use witty_platform::{Stream, connect_at, peer_pid};
use witty_protocol::{
    AttachTo, ClientMsg, FrameReader, LayoutNode, PROTO_VERSION, ServerMsg, TermUpdate, TerminalId,
    WireText, WorkspaceView, write_client_msg,
};

use super::systemd::{TestUnit, require_user_manager, unit_log};
use super::{Stray, keeper_log, keeper_pid, server_command, server_command_at};

pub const LIVENESS: Duration = Duration::from_secs(12);

/// How long a killed server's replacement may take to answer: the keeper restarts it at once.
pub const REPLACED: Duration = Duration::from_secs(5);

/// Process `pid`'s parent, from `/proc/<pid>/stat` (its fourth field, after the parenthesised name, which may
/// itself hold spaces or parentheses).
pub fn parent_of(pid: u32) -> u32 {
    try_parent_of(pid).expect("read the parent from stat")
}

/// [`parent_of`], `None` once `pid` has gone.
pub fn try_parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// Process `pid`'s command line, its arguments joined by spaces.
pub fn cmdline(pid: u32) -> String {
    std::fs::read(format!("/proc/{pid}/cmdline")).map_or_else(
        |_| String::new(),
        |b| String::from_utf8_lossy(&b).replace('\0', " "),
    )
}

/// The children of `parent` and their names, from `/proc`.
pub fn children_of(parent: u32) -> Vec<(u32, String)> {
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
            (try_parent_of(pid)? == parent).then(|| (pid, comm.trim_end().to_owned()))
        })
        .collect()
}

/// The first child of `parent` named `name`, from `/proc`.
pub fn child_named(parent: u32, name: &str) -> Option<u32> {
    children_of(parent)
        .into_iter()
        .find_map(|(pid, comm)| (comm == name).then_some(pid))
}

/// Polls `find` until it gives a value, failing with `what` after [`LIVENESS`].
pub fn poll<T>(what: &str, find: impl FnMut() -> Option<T>) -> T {
    poll_within(what, LIVENESS, find)
}

/// Polls `find` until it gives a value, failing with `what` after `within`.
pub fn poll_within<T>(what: &str, within: Duration, find: impl FnMut() -> Option<T>) -> T {
    try_poll(within, find).unwrap_or_else(|| panic!("{what}: not within {within:?}"))
}

/// Polls `find` until it gives a value, `None` after `within`.
fn try_poll<T>(within: Duration, mut find: impl FnMut() -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + within;
    loop {
        if let Some(v) = find() {
            return Some(v);
        }
        if Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// The server's log in the sandbox `tmp`. A server the keeper started writes it through its standard output.
pub fn server_log(tmp: &Path) -> String {
    std::fs::read_to_string(tmp.join("state").join("witty").join("server.log")).unwrap_or_default()
}

/// The exit code in the first line of the server log `log` that holds `event` and names `term`
/// (`<event> terminal=<term> code=<code>`), as logged (`Some(7)`).
pub fn logged_code(log: &str, event: &str, term: TerminalId) -> Option<String> {
    let id = format!("terminal={}", term.0);
    log.lines()
        .filter(|l| l.contains(event))
        .find(|l| l.split_whitespace().any(|w| w == id))?
        .split_whitespace()
        .find_map(|w| w.strip_prefix("code=").map(str::to_owned))
}

/// The terminals the saved layouts in the sandbox `tmp` name, in order; none before the first save.
pub fn saved_terminals(tmp: &Path) -> Vec<TerminalId> {
    let file = tmp.join("state").join("witty").join("layouts.json");
    let Ok(bytes) = std::fs::read(file) else {
        return Vec::new();
    };
    let layout = decode_layout(&bytes).expect("the saved layouts");
    let tabs = layout.workspaces.iter().flat_map(|w| &w.tabs);
    tabs.flat_map(|t| t.terminals())
        .filter_map(|t| t.id.map(|id| TerminalId(id.get())))
        .collect()
}

/// The pid a shell or program wrote to `file`, once the line is whole.
pub fn pid_in(file: &Path) -> u32 {
    poll(&format!("a pid in {}", file.display()), || {
        let text = std::fs::read_to_string(file).ok()?;
        text.strip_suffix('\n')?.trim().parse().ok()
    })
}

/// The keeper and the server it runs, from [`start`]. Dropped by a test that panicked, it kills the keeper first, so
/// it restarts nothing, then every process the keeper still had as a child (a server it restarted that the test has
/// not found yet, the shells a killed server left with it), then the server.
pub struct Started {
    pub keeper_pid: u32,
    pub keeper: Stray,
    pub server_pid: u32,
    pub server: Stray,
}

/// Starts `witty-server` in the sandbox `tmp`, its terminals running `/bin/sh`, with `WITTY_LOG` set to `log` if
/// given (a server the keeper restarts gets the same environment), and connects to it.
pub fn start(tmp: &Path, runtime: &Path, log: Option<&str>) -> (Started, Stream) {
    start_with(tmp, runtime, log, &[])
}

/// Makes `/bin/sh` the shell of every terminal in the sandbox `tmp`: the user's login shell comes before `$SHELL`, so
/// the setting names the shell outright.
pub fn use_sh(tmp: &Path) {
    use_shell(tmp, &["/bin/sh"]);
}

/// Makes `shell`, a program and its arguments, what every terminal in the sandbox `tmp` runs.
pub fn use_shell(tmp: &Path, shell: &[&str]) {
    let config = tmp.join("config").join("witty");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::write(config.join("config.toml"), format!("shell = {shell:?}\n"))
        .expect("config.toml");
}

/// [`start`], with `env` added to the server's environment.
pub fn start_with(
    tmp: &Path,
    runtime: &Path,
    log: Option<&str>,
    env: &[(&str, &OsStr)],
) -> (Started, Stream) {
    use_sh(tmp);
    let mut cmd = server_command(tmp, runtime);
    if let Some(level) = log {
        cmd.env("WITTY_LOG", level);
    }
    cmd.envs(env.iter().copied());
    let out = cmd
        .stderr(Stdio::piped())
        .output()
        .expect("run witty-server");
    // The keeper first: a test that fails below still kills it.
    let keeper = keeper_pid(tmp).and_then(|pid| Some((pid, Stray::open(pid, "witty-keeper")?)));
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{}{}",
        out.status,
        String::from_utf8_lossy(&out.stderr),
        keeper_log(tmp)
    );
    let keeper = keeper.expect("the keeper runs");
    connect(runtime, keeper, || keeper_log(tmp))
}

/// A copy of `witty-server`, alone in a folder of the sandbox `tmp`: with that folder as its `PATH` it finds no keeper
/// to start. A child another test forked during the copy holds it open for writing until it execs, and until then it
/// cannot be run.
pub fn server_without_a_keeper(tmp: &Path) -> PathBuf {
    let bin = tmp.join("bin");
    std::fs::create_dir(&bin).expect("bin dir");
    let exe = bin.join("witty-server");
    std::fs::copy(env!("CARGO_BIN_EXE_witty-server"), &exe).expect("copy witty-server");
    exe
}

/// Connects to the server in `runtime`, once it answers: a starter also succeeds with the server still starting. A
/// failure shows what `log` gives. Returns the server and its pid with the connection.
fn connect_server(runtime: &Path, log: impl Fn() -> String) -> (Stray, u32, Stream) {
    let sock = runtime.join("witty").join("server.sock");
    let stream = try_poll(LIVENESS, || connect_at(&sock).ok())
        .unwrap_or_else(|| panic!("the server does not answer; {}", log()));
    let pid = peer_pid(&stream).expect("the server's pid");
    let server = Stray::open(pid, "witty-server").expect("the server runs");
    (server, pid, stream)
}

/// [`connect_server`], the server the one that `keeper` (its pid and handle) runs.
fn connect(
    runtime: &Path,
    (keeper_pid, keeper): (u32, Stray),
    log: impl Fn() -> String,
) -> (Started, Stream) {
    let (server, server_pid, stream) = connect_server(runtime, log);
    let started = Started {
        keeper_pid,
        keeper,
        server_pid,
        server,
    };
    (started, stream)
}

/// [`start`], the starter run as a user service of its own that a memory kill stops whole, as a desktop runs the apps
/// it launches; each of `props` is one more property of the service. The sandbox gets a link to the user's bus. A
/// `config.toml` the test wrote is kept.
pub fn start_in_unit(tmp: &Path, runtime: &Path, props: &[&str]) -> (Started, Stream, TestUnit) {
    start_command_in_unit(&server_command(tmp, runtime), tmp, runtime, props)
}

/// [`start_in_unit`], the starter being `command`.
pub fn start_command_in_unit(
    command: &Command,
    tmp: &Path,
    runtime: &Path,
    props: &[&str],
) -> (Started, Stream, TestUnit) {
    let unit = run_in_unit(command, tmp, runtime, props);
    let log = || format!("{}{}", unit_log(unit.name()), keeper_log(tmp));
    let keeper = try_poll(LIVENESS, || {
        let pid = keeper_pid(tmp)?;
        Some((pid, Stray::open(pid, "witty-keeper")?))
    });
    let keeper = keeper.unwrap_or_else(|| panic!("the keeper does not run; {}", log()));
    let (started, stream) = connect(runtime, keeper, log);
    (started, stream, unit)
}

/// [`start_in_unit`] with no keeper to be found ([`server_without_a_keeper`]), so the starter starts the server itself.
/// Returns the server and its pid too; it is killed on drop, so a test that panics leaves nothing running. For one test
/// thread, as the copy is run only once.
pub fn start_in_unit_without_a_keeper(
    tmp: &Path,
    runtime: &Path,
    props: &[&str],
) -> (Stray, u32, Stream, TestUnit) {
    let exe = server_without_a_keeper(tmp);
    let mut command = server_command_at(&exe, tmp, runtime);
    command.env("PATH", exe.parent().expect("the copy's folder"));
    let unit = run_in_unit(&command, tmp, runtime, props);
    let (server, pid, stream) = connect_server(runtime, || unit_log(unit.name()));
    (server, pid, stream, unit)
}

/// Runs `command`, a starter in the sandbox `tmp`, as [`start_in_unit`] says.
fn run_in_unit(command: &Command, tmp: &Path, runtime: &Path, props: &[&str]) -> TestUnit {
    let bus = require_user_manager();
    std::os::unix::fs::symlink(bus, runtime.join("bus")).expect("link the user's bus");
    if !tmp.join("config/witty/config.toml").exists() {
        use_sh(tmp);
    }
    let unit = TestUnit::new(runtime);
    let mut cmd = Command::new("systemd-run");
    cmd.args(["--user", "--collect", "--quiet"])
        .arg(format!("--unit={}", unit.name()))
        .arg(format!("--working-directory={}", tmp.display()))
        .args(["-p", "OOMPolicy=stop", "-p", "ExitType=cgroup"]);
    for prop in props {
        cmd.args(["-p", prop]);
    }
    for (name, value) in command.get_envs() {
        let name = name.to_string_lossy();
        match value {
            Some(value) => cmd.arg(format!("--setenv={name}={}", value.to_string_lossy())),
            None => cmd.args(["-p", &format!("UnsetEnvironment={name}")]),
        };
    }
    let out = cmd
        .arg(command.get_program())
        .stdin(Stdio::null())
        .output()
        .expect("run systemd-run");
    assert!(
        out.status.success(),
        "systemd-run exited with {}; stderr:\n{}{}",
        out.status,
        String::from_utf8_lossy(&out.stderr),
        unit_log(unit.name())
    );
    unit
}

impl Started {
    /// Kills the server with `SIGKILL` through its pidfd, as a crash would, and waits for the server the keeper
    /// starts in its place to answer on `runtime`'s socket within [`REPLACED`]. Returns a connection to it.
    pub fn crash_server(&mut self, tmp: &Path, runtime: &Path) -> Stream {
        self.kill_server();
        self.replacement(tmp, runtime)
    }

    /// Kills the server with `SIGKILL` through its pidfd and waits for it to exit.
    pub fn kill_server(&self) {
        assert!(self.server.kill(LIVENESS), "the server outlived SIGKILL");
    }

    /// Waits for the server the keeper starts in place of the killed one to answer on `runtime`'s socket within
    /// [`REPLACED`]. Returns a connection to it.
    pub fn replacement(&mut self, tmp: &Path, runtime: &Path) -> Stream {
        let crashed = self.server_pid;
        let sock = runtime.join("witty").join("server.sock");
        let (stream, pid) = poll_within("a new server answers", REPLACED, || {
            let stream = connect_at(&sock).ok()?;
            let pid = peer_pid(&stream).filter(|&pid| pid != crashed)?;
            Some((stream, pid))
        });
        self.server = Stray::open(pid, "witty-server").expect("the new server runs");
        self.server_pid = pid;
        assert_eq!(
            try_parent_of(pid),
            Some(self.keeper_pid),
            "the new server is not the keeper's child; {}",
            keeper_log(tmp)
        );
        stream
    }

    /// Stops the server, and checks that the keeper, left holding nothing, then exits by itself.
    pub fn stop(&self, tmp: &Path) {
        assert!(self.server.stop(LIVENESS), "the server kept running");
        assert!(
            self.keeper.exits_within(LIVENESS),
            "the keeper kept running after its last server; {}",
            keeper_log(tmp)
        );
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        if self.keeper.has_exited() {
            return;
        }
        // Opened while the keeper still runs, so none of these pids can name another process yet.
        let children: Vec<Stray> = children_of(self.keeper_pid)
            .into_iter()
            .filter_map(|(pid, name)| Stray::open(pid, &name))
            .collect();
        self.keeper.kill(LIVENESS);
        drop(children);
    }
}

/// A window on the server: the protocol by hand, its messages read on their own thread so the server never finds
/// it not reading. It mirrors each terminal's screen from the updates, and acknowledges each as drawn.
pub struct Window {
    stream: Arc<Stream>,
    msgs: Receiver<ServerMsg>,
    /// Each terminal's rows, as text.
    screens: HashMap<TerminalId, Vec<String>>,
}

/// Reads an `Arc<Stream>`.
pub struct Shared(Arc<Stream>);

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Window {
    /// Says hello and attaches to the default workspace on `stream`.
    pub fn attach(stream: Stream) -> Self {
        let stream = Arc::new(stream);
        let window = Self {
            stream: Arc::clone(&stream),
            msgs: {
                let (tx, rx) = unbounded();
                let mut reader = FrameReader::new(Shared(stream));
                thread::spawn(move || {
                    while let Ok(Some(msg)) = reader.read_msg::<ServerMsg>() {
                        if tx.send(msg).is_err() {
                            return;
                        }
                    }
                });
                rx
            },
            screens: HashMap::new(),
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
        window.send(&ClientMsg::Pace { refresh_hz: 60.0 });
        window
    }

    pub fn send(&self, msg: &ClientMsg) {
        write_client_msg(&mut &*self.stream, msg).expect("send to the server");
    }

    /// Types `text` into `term`.
    pub fn type_text(&self, term: TerminalId, text: &str) {
        self.send(&ClientMsg::Text {
            term,
            text: WireText::cut(text),
        });
    }

    /// The next message, by `deadline`; a screen update is mirrored and acknowledged first.
    pub fn next(&mut self, deadline: Instant) -> Result<ServerMsg, RecvTimeoutError> {
        let msg = self.msgs.recv_deadline(deadline)?;
        if let ServerMsg::TermUpdate(u) = &msg {
            self.mirror(u);
            // A server that has gone is reported by the next wait, not here.
            let _ = write_client_msg(
                &mut &*self.stream,
                &ClientMsg::FrameDone {
                    seq: u.seq,
                    draw_ms: 0.0,
                },
            );
        }
        Ok(msg)
    }

    fn mirror(&mut self, u: &TermUpdate) {
        let rows = self.screens.entry(u.term).or_default();
        if u.full || rows.len() != usize::from(u.rows) {
            *rows = vec![String::new(); usize::from(u.rows)];
        }
        for row in &u.changed {
            if let Some(slot) = rows.get_mut(usize::from(row.index)) {
                *slot = row.runs.iter().map(|r| r.text.as_str()).collect();
            }
        }
    }

    /// The first workspace view that `cond` holds for.
    pub fn workspace(&mut self, cond: impl Fn(&WorkspaceView) -> bool) -> WorkspaceView {
        let deadline = Instant::now() + LIVENESS;
        loop {
            match self.next(deadline) {
                Ok(ServerMsg::Workspace(w)) if cond(&w) => return w,
                Ok(_) => {}
                Err(e) => panic!("no such workspace view: {e}"),
            }
        }
    }

    /// `term`'s rows, as text.
    pub fn rows(&self, term: TerminalId) -> &[String] {
        self.screens.get(&term).map_or(&[], Vec::as_slice)
    }

    /// `term`'s rows once `cond` holds for them, failing with `what` and the screen after [`LIVENESS`].
    pub fn screen(
        &mut self,
        term: TerminalId,
        what: &str,
        cond: impl Fn(&[String]) -> bool,
    ) -> Vec<String> {
        let deadline = Instant::now() + LIVENESS;
        loop {
            let rows = self.rows(term);
            if cond(rows) {
                return rows.to_vec();
            }
            if let Err(e) = self.next(deadline) {
                let rows = self.rows(term);
                panic!(
                    "{what}: not within {LIVENESS:?} ({e}); the screen:\n{}",
                    rows.join("\n")
                );
            }
        }
    }
}

/// Whether any row of `rows` holds `text`.
pub fn shows(rows: &[String], text: &str) -> bool {
    rows.iter().any(|r| r.contains(text))
}

/// The terminals of a tab.
pub fn leaves(view: &WorkspaceView, tab: usize) -> Vec<TerminalId> {
    view.tabs[tab]
        .layout()
        .expect("terminal tab")
        .nodes
        .iter()
        .filter_map(|n| match n {
            LayoutNode::Leaf(t) => Some(*t),
            LayoutNode::Split { .. } => None,
        })
        .collect()
}

/// A window on a fresh server, and its first tab's terminal.
pub fn first_terminal(stream: Stream) -> (Window, TerminalId) {
    let mut window = Window::attach(stream);
    let view = window.workspace(|w| !w.tabs.is_empty());
    let term = leaves(&view, 0)[0];
    (window, term)
}

/// A window on the server that took the terminals over, showing the workspace that holds `term`.
pub fn reattach(stream: Stream, term: TerminalId) -> Window {
    let mut window = Window::attach(stream);
    window.workspace(|w| (0..w.tabs.len()).any(|tab| leaves(w, tab).contains(&term)));
    window
}

/// The first terminal `wanted` holds for, and the workspace it is in, on a server that took terminals over: in the
/// workspace `window` shows, or in the detached "Recovered" one, which the window then switches to.
pub fn find_terminal(
    window: &mut Window,
    tmp: &Path,
    wanted: impl Fn(TerminalId) -> bool,
) -> (WorkspaceView, TerminalId) {
    let deadline = Instant::now() + LIVENESS;
    let mut switched = false;
    loop {
        match window.next(deadline) {
            Ok(ServerMsg::Workspace(w)) => {
                let mut terms = (0..w.tabs.len()).flat_map(|tab| leaves(&w, tab));
                if let Some(term) = terms.find(|&t| wanted(t)) {
                    return (w, term);
                }
            }
            Ok(ServerMsg::Workspaces(list)) if !switched => {
                if let Some(recovered) = list.iter().find(|w| &*w.name == "Recovered" && !w.shown) {
                    switched = true;
                    window.send(&ClientMsg::SwitchWorkspace {
                        to: AttachTo::Workspace(recovered.id),
                        launch: None,
                    });
                }
            }
            Ok(_) => {}
            Err(e) => panic!("the terminal is in no workspace: {e}; {}", keeper_log(tmp)),
        }
    }
}

/// The shell of `term` writes its pid to `<tmp>/<name>`, and is held as a stray.
pub fn shell_of(window: &Window, term: TerminalId, tmp: &Path, name: &str) -> (u32, Stray) {
    let file = tmp.join(name);
    window.type_text(term, &format!("echo $$ > '{}'\r", file.display()));
    let pid = pid_in(&file);
    let shell = Stray::open(pid, "sh").expect("the shell runs");
    (pid, shell)
}

/// Checks that `term` in `window` still runs the shell `pid`, not a fresh one under the same id: a server that took
/// nothing over issues ids from the start again.
pub fn same_shell(window: &mut Window, term: TerminalId, pid: u32) {
    window.type_text(term, "echo shell-$$\r");
    let expected = format!("shell-{pid}");
    window.screen(
        term,
        &format!("{expected}, the shell from before the crash"),
        |rows| rows.iter().any(|r| r.trim_end() == expected),
    );
}
