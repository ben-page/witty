//! What the keeper tests (`keeper`, `crash`, `orphans`, `memory_kill`) share: a server started through the keeper, by
//! hand or in a systemd unit of its own, the protocol by hand as a window, and the `/proc`, systemd and polling helpers
//! they check with.

use std::collections::{BTreeSet, HashMap};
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

use super::{Stray, keeper_log, keeper_pid, server_command};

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
pub fn poll_within<T>(what: &str, within: Duration, mut find: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + within;
    loop {
        if let Some(v) = find() {
            return v;
        }
        assert!(Instant::now() < deadline, "{what}: not within {within:?}");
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
    let config = tmp.join("config").join("witty");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::write(config.join("config.toml"), "shell = [\"/bin/sh\"]\n").expect("config.toml");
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
    connect(runtime, keeper.expect("the keeper runs"))
}

/// Connects to the server that `keeper` (its pid and handle) runs, once it answers: a starter also succeeds with the
/// server still starting.
fn connect(runtime: &Path, (keeper_pid, keeper): (u32, Stray)) -> (Started, Stream) {
    let sock = runtime.join("witty").join("server.sock");
    let stream = poll("the server answers", || connect_at(&sock).ok());
    let server_pid = peer_pid(&stream).expect("the server's pid");
    let server = Stray::open(server_pid, "witty-server").expect("the server runs");
    let started = Started {
        keeper_pid,
        keeper,
        server_pid,
        server,
    };
    (started, stream)
}

/// Process `pid`'s cgroup, the path on the `0::` line of `/proc/<pid>/cgroup`; `None` once it has gone.
fn cgroup_of(pid: u32) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let path = text.lines().find_map(|l| l.strip_prefix("0::"))?;
    Some(path.to_owned())
}

/// The systemd unit process `pid` runs in: the last component of its cgroup.
pub fn unit_of(pid: u32) -> String {
    let cgroup = cgroup_of(pid).expect("the process's cgroup");
    cgroup.rsplit('/').next().unwrap_or_default().to_owned()
}

/// What `program` prints, or why it failed.
fn output_of(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("run {program}: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_owned())
    } else {
        Err(format!(
            "{program} {}: {}: {}",
            args.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim_end()
        ))
    }
}

/// The property `name` of `unit`. A unit systemd no longer has is `inactive`, its other properties empty.
fn property(unit: &str, name: &str) -> String {
    let name = format!("--property={name}");
    output_of("systemctl", &["--user", "show", "--value", &name, unit]).expect("ask systemd")
}

/// The folder of `cgroup` in the cgroup file system.
fn cgroup_dir(cgroup: &str) -> PathBuf {
    Path::new("/sys/fs/cgroup").join(cgroup.trim_start_matches('/'))
}

/// Fails, naming what is missing, unless `systemd-run --user` can start a unit whose memory can be limited. Returns the
/// socket of the user's bus.
fn require_user_manager() -> PathBuf {
    let runtime =
        std::env::var_os("XDG_RUNTIME_DIR").expect("no XDG_RUNTIME_DIR in the environment");
    let bus = Path::new(&runtime).join("bus");
    assert!(bus.exists(), "no user bus at {}", bus.display());
    output_of("systemd-run", &["--version"]).unwrap_or_else(|e| panic!("no systemd-run: {e}"));
    let show = ["--user", "show", "--value", "--property=ControlGroup"];
    let cgroup =
        output_of("systemctl", &show).unwrap_or_else(|e| panic!("no systemd user manager: {e}"));
    let controllers = cgroup_dir(&cgroup).join("cgroup.controllers");
    let controllers = std::fs::read_to_string(&controllers)
        .unwrap_or_else(|e| panic!("no cgroup v2: read {}: {e}", controllers.display()));
    assert!(
        controllers.split_whitespace().any(|c| c == "memory"),
        "the systemd user manager has no memory controller, only: {controllers}"
    );
    bus
}

/// The user service a test's starter runs in, and with it every process that is placed nowhere else. Dropped, it stops
/// the service and each scope that holds a process of the same sandbox.
pub struct TestUnit {
    name: String,
    /// The sandbox's runtime directory: the processes with it in their environment are the test's.
    runtime: PathBuf,
}

impl TestUnit {
    /// Runs `systemctl --user <verb> <unit> <args>`, only on a unit [`TestUnit::check_ours`] allows. Every change a
    /// test makes to a unit goes through here: the test itself may run in a terminal of the user's own Witty.
    fn change(&self, verb: &str, unit: &str, args: &[&str]) -> Result<(), String> {
        self.check_ours(unit)?;
        output_of("systemctl", &[&["--user", verb, unit], args].concat()).map(drop)
    }

    /// Refuses every unit but this one and the scopes of this sandbox, and any unit this test process is in.
    fn check_ours(&self, unit: &str) -> Result<(), String> {
        let own = cgroup_of(std::process::id()).ok_or("the test's own unit is unknown")?;
        if own.split('/').any(|part| part == unit) {
            return Err(format!("{unit} holds the test itself"));
        }
        if unit == self.name || self.scopes().contains(unit) {
            return Ok(());
        }
        Err(format!("{unit} is not a unit of this test"))
    }

    /// The scopes Witty made that hold a process of this sandbox.
    fn scopes(&self) -> BTreeSet<String> {
        let ours = [
            b"XDG_RUNTIME_DIR=",
            self.runtime.as_os_str().as_encoded_bytes(),
        ]
        .concat();
        let Ok(dir) = std::fs::read_dir("/proc") else {
            return BTreeSet::new();
        };
        dir.flatten()
            .filter_map(|e| {
                let pid: u32 = e.file_name().to_str()?.parse().ok()?;
                let cgroup = cgroup_of(pid)?;
                let unit = cgroup.rsplit('/').next()?;
                let name = unit.strip_suffix(".scope")?;
                if !name.starts_with("witty-terminal-") && !name.starts_with("witty-server-") {
                    return None;
                }
                let env = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
                env.split(|&b| b == 0)
                    .any(|var| var == ours)
                    .then(|| unit.to_owned())
            })
            .collect()
    }

    /// Limits `unit` to 256 MiB of memory and no swap, and returns once the kernel has both limits.
    pub fn limit_memory(&self, unit: &str) {
        let limits = ["--runtime", "MemoryMax=256M", "MemorySwapMax=0"];
        self.change("set-property", unit, &limits)
            .unwrap_or_else(|e| panic!("limit the memory of {unit}: {e}"));
        let dir = cgroup_dir(&property(unit, "ControlGroup"));
        poll(&format!("the memory limits in {}", dir.display()), || {
            let limit = |file| std::fs::read_to_string(dir.join(file)).ok();
            let set = limit("memory.max")?.trim_end() == "268435456"
                && limit("memory.swap.max")?.trim_end() == "0";
            set.then_some(())
        });
    }
}

impl Drop for TestUnit {
    fn drop(&mut self) {
        // The server's scope sorts before the terminals': the shells ignore `SIGTERM`, and end with their terminals.
        for unit in self.scopes().iter().chain([&self.name]) {
            // Refused or already gone: nothing of this test's is left to stop.
            let _ = self.change("stop", unit, &[]);
        }
    }
}

/// Waits until systemd has dealt with a memory kill in `unit`: the unit runs on, or has stopped whole.
pub fn wait_for_memory_kill(unit: &str) {
    // The message systemd logs for a unit that lost a process to the kernel's memory killer.
    let of_unit = format!("USER_UNIT={unit}");
    let kill = "MESSAGE_ID=fe6faa94e7774663a0da52717891d8ef";
    poll(&format!("systemd handles a memory kill in {unit}"), || {
        // The log first: once it has the message, systemd has also decided whether the unit stops.
        let logged = !journal(&[&of_unit, kill]).is_empty();
        match property(unit, "ActiveState").as_str() {
            "active" => logged,
            state => state == "inactive" || state == "failed",
        }
        .then_some(())
    });
}

/// The journal's lines that match `matches`, empty if there are none.
fn journal(matches: &[&str]) -> String {
    let args = [&["--quiet", "--no-pager", "--output=short-iso"], matches].concat();
    output_of("journalctl", &args).unwrap_or_default()
}

/// What systemd logged about `unit`, for failure messages.
pub fn unit_log(unit: &str) -> String {
    format!("{unit}:\n{}", journal(&[&format!("USER_UNIT={unit}")]))
}

/// [`start`], the starter run as a user service of its own that a memory kill stops whole, as a desktop runs the apps
/// it launches; each of `props` is one more property of the service. The sandbox gets a link to the user's bus. A
/// `config.toml` the test wrote is kept.
pub fn start_in_unit(tmp: &Path, runtime: &Path, props: &[&str]) -> (Started, Stream, TestUnit) {
    let bus = require_user_manager();
    std::os::unix::fs::symlink(bus, runtime.join("bus")).expect("link the user's bus");
    if !tmp.join("config/witty/config.toml").exists() {
        use_sh(tmp);
    }
    let nonce = std::fs::read_to_string("/proc/sys/kernel/random/uuid").expect("a random name");
    let unit = TestUnit {
        name: format!("witty-test-{}.service", nonce.trim_end()),
        runtime: runtime.to_owned(),
    };
    let command = server_command(tmp, runtime);
    let mut cmd = Command::new("systemd-run");
    cmd.args(["--user", "--collect", "--quiet"])
        .arg(format!("--unit={}", unit.name))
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
        "systemd-run exited with {}; stderr:\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let keeper = poll(&format!("the keeper starts in {}", unit.name), || {
        let pid = keeper_pid(tmp)?;
        Some((pid, Stray::open(pid, "witty-keeper")?))
    });
    let (started, stream) = connect(runtime, keeper);
    (started, stream, unit)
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

#[cfg(test)]
mod tests {
    use std::mem::ManuallyDrop;

    use super::*;

    /// A unit that is never stopped, so a check that is wrong cannot reach a real one.
    fn unit(name: &str) -> ManuallyDrop<TestUnit> {
        ManuallyDrop::new(TestUnit {
            name: name.to_owned(),
            runtime: "/nonexistent/sandbox".into(),
        })
    }

    #[test]
    fn a_test_may_change_its_own_unit_only() {
        let ours = unit("witty-test-ours.service");

        assert_eq!(ours.check_ours("witty-test-ours.service"), Ok(()));
        for other in [
            "witty-test-other.service",
            "witty-terminal-1-other.scope",
            "witty-server-other.scope",
        ] {
            assert!(ours.check_ours(other).is_err(), "{other} was allowed");
        }
    }

    #[test]
    fn a_unit_the_test_itself_runs_in_is_refused_under_any_name() {
        let own = cgroup_of(std::process::id()).expect("the test's cgroup");
        for part in own.split('/').filter(|part| !part.is_empty()) {
            assert!(unit(part).check_ours(part).is_err(), "{part} was allowed");
        }
    }
}
