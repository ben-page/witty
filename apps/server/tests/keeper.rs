//! A server started the usual way (no `--foreground`) runs as the keeper's child (ADR-0037, #372): `jetty-server`
//! asks the keeper to start it, starting the keeper first when none runs. That server registers each terminal with
//! the keeper, and ending a terminal closes the keeper's copy, so its program gets its hangup. A server killed with
//! `SIGKILL` is restarted by the keeper at once, and the new server takes the terminals over: their programs keep
//! running, and are usable in a new window.
//!
//! Sandboxed (see `support`): the keeper and the server can never reach the user's own. Each test stops the server
//! it caused and checks that the keeper then exits by itself; anything still running at a panic is killed.
#![allow(clippy::expect_used)]

mod support;

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};
use jetty_platform::{
    Stream, connect_at, keeper_socket_in, peer_pid, recv_with_fds, send_with_fds, seq_connect_at,
    wait_readable,
};
use jetty_protocol::keeper::{
    FromKeeper, HeldTerminal, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
};
use jetty_protocol::{
    AttachTo, ClientMsg, FrameReader, LayoutNode, PROTO_VERSION, ServerMsg, TermUpdate, TerminalId,
    WireText, WorkspaceView, write_client_msg,
};
use support::{
    Stray, keeper_log, keeper_pid, require_keeper, runtime_dir, server_command, server_command_at,
};

/// How long each step waits.
const LIVENESS: Duration = Duration::from_secs(12);

/// How long a killed server's replacement may take to answer: the keeper restarts it at once.
const REPLACED: Duration = Duration::from_secs(5);

/// Process `pid`'s parent, from `/proc/<pid>/stat` (its fourth field, after the parenthesised name, which may
/// itself hold spaces or parentheses).
fn parent_of(pid: u32) -> u32 {
    try_parent_of(pid).expect("read the parent from stat")
}

/// [`parent_of`], `None` once `pid` has gone.
fn try_parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

/// Process `pid`'s command line, its arguments joined by spaces.
fn cmdline(pid: u32) -> String {
    std::fs::read(format!("/proc/{pid}/cmdline")).map_or_else(
        |_| String::new(),
        |b| String::from_utf8_lossy(&b).replace('\0', " "),
    )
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
            (try_parent_of(pid)? == parent).then(|| (pid, comm.trim_end().to_owned()))
        })
        .collect()
}

/// The first child of `parent` named `name`, from `/proc`.
fn child_named(parent: u32, name: &str) -> Option<u32> {
    children_of(parent)
        .into_iter()
        .find_map(|(pid, comm)| (comm == name).then_some(pid))
}

/// Polls `find` until it gives a value, failing with `what` after [`LIVENESS`].
fn poll<T>(what: &str, find: impl FnMut() -> Option<T>) -> T {
    poll_within(what, LIVENESS, find)
}

/// Polls `find` until it gives a value, failing with `what` after `within`.
fn poll_within<T>(what: &str, within: Duration, mut find: impl FnMut() -> Option<T>) -> T {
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
fn server_log(tmp: &Path) -> String {
    std::fs::read_to_string(tmp.join("state").join("jetty").join("server.log")).unwrap_or_default()
}

/// The pid a shell or program wrote to `file`, once the line is whole.
fn pid_in(file: &Path) -> u32 {
    poll(&format!("a pid in {}", file.display()), || {
        let text = std::fs::read_to_string(file).ok()?;
        text.strip_suffix('\n')?.trim().parse().ok()
    })
}

/// The keeper and the server it runs, from [`start`]. Dropped by a test that panicked, it kills the keeper first, so
/// it restarts nothing, then every process the keeper still had as a child (a server it restarted that the test has
/// not found yet, the shells a killed server left with it), then the server.
struct Started {
    keeper_pid: u32,
    keeper: Stray,
    server_pid: u32,
    server: Stray,
}

/// Starts `jetty-server` in the sandbox `tmp`, its terminals running `/bin/sh`, with `JETTY_LOG` set to `log` if
/// given (a server the keeper restarts gets the same environment), and connects to it.
fn start(tmp: &Path, runtime: &Path, log: Option<&str>) -> (Started, Stream) {
    start_with(tmp, runtime, log, &[])
}

/// [`start`], with `env` added to the server's environment.
fn start_with(
    tmp: &Path,
    runtime: &Path,
    log: Option<&str>,
    env: &[(&str, &OsStr)],
) -> (Started, Stream) {
    // The user's login shell comes before `$SHELL`: the setting names the shell outright.
    let config = tmp.join("config").join("jetty");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::write(config.join("config.toml"), "shell = [\"/bin/sh\"]\n").expect("config.toml");
    let mut cmd = server_command(tmp, runtime);
    if let Some(level) = log {
        cmd.env("JETTY_LOG", level);
    }
    cmd.envs(env.iter().copied());
    let out = cmd
        .stderr(Stdio::piped())
        .output()
        .expect("run jetty-server");
    // The keeper first: a test that fails below still kills it.
    let keeper = keeper_pid(tmp).and_then(|pid| Some((pid, Stray::open(pid, "jetty-keeper")?)));
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{}{}",
        out.status,
        String::from_utf8_lossy(&out.stderr),
        keeper_log(tmp)
    );
    let (keeper_pid, keeper) = keeper.expect("the keeper runs");
    let stream =
        connect_at(&runtime.join("jetty").join("server.sock")).expect("the server answers");
    let server_pid = peer_pid(&stream).expect("the server's pid");
    let server = Stray::open(server_pid, "jetty-server").expect("the server runs");
    let started = Started {
        keeper_pid,
        keeper,
        server_pid,
        server,
    };
    (started, stream)
}

impl Started {
    /// Kills the server with `SIGKILL` through its pidfd, as a crash would, and waits for the server the keeper
    /// starts in its place to answer on `runtime`'s socket within [`REPLACED`]. Returns a connection to it.
    fn crash_server(&mut self, tmp: &Path, runtime: &Path) -> Stream {
        self.kill_server();
        self.replacement(tmp, runtime)
    }

    /// Kills the server with `SIGKILL` through its pidfd and waits for it to exit.
    fn kill_server(&self) {
        assert!(self.server.kill(LIVENESS), "the server outlived SIGKILL");
    }

    /// Waits for the server the keeper starts in place of the killed one to answer on `runtime`'s socket within
    /// [`REPLACED`]. Returns a connection to it.
    fn replacement(&mut self, tmp: &Path, runtime: &Path) -> Stream {
        let crashed = self.server_pid;
        let sock = runtime.join("jetty").join("server.sock");
        let (stream, pid) = poll_within("a new server answers", REPLACED, || {
            let stream = connect_at(&sock).ok()?;
            let pid = peer_pid(&stream).filter(|&pid| pid != crashed)?;
            Some((stream, pid))
        });
        self.server = Stray::open(pid, "jetty-server").expect("the new server runs");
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
    fn stop(&self, tmp: &Path) {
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

/// What the keeper in `runtime` holds, asked as a starter would (any connection may list).
fn held(runtime: &Path) -> Vec<HeldTerminal> {
    let stream =
        seq_connect_at(&keeper_socket_in(&runtime.join("jetty"))).expect("connect to the keeper");
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let mut ask = |msg: &ToKeeper| -> FromKeeper {
        send_with_fds(&stream, &encode(msg).expect("encode"), &[]).expect("send");
        assert!(
            wait_readable(&stream, Some(LIVENESS)).expect("wait"),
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

/// A window on the server: the protocol by hand, its messages read on their own thread so the server never finds
/// it not reading. It mirrors each terminal's screen from the updates, and acknowledges each as drawn.
struct Window {
    stream: Arc<Stream>,
    msgs: Receiver<ServerMsg>,
    /// Each terminal's rows, as text.
    screens: HashMap<TerminalId, Vec<String>>,
}

/// Reads an `Arc<Stream>`.
struct Shared(Arc<Stream>);

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Window {
    /// Says hello and attaches to the default workspace on `stream`.
    fn attach(stream: Stream) -> Self {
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

    fn send(&self, msg: &ClientMsg) {
        write_client_msg(&mut &*self.stream, msg).expect("send to the server");
    }

    /// Types `text` into `term`.
    fn type_text(&self, term: TerminalId, text: &str) {
        self.send(&ClientMsg::Text {
            term,
            text: WireText::cut(text),
        });
    }

    /// The next message, by `deadline`; a screen update is mirrored and acknowledged first.
    fn next(&mut self, deadline: Instant) -> Result<ServerMsg, RecvTimeoutError> {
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
    fn workspace(&mut self, cond: impl Fn(&WorkspaceView) -> bool) -> WorkspaceView {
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
    fn rows(&self, term: TerminalId) -> &[String] {
        self.screens.get(&term).map_or(&[], Vec::as_slice)
    }

    /// `term`'s rows once `cond` holds for them, failing with `what` and the screen after [`LIVENESS`].
    fn screen(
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
fn shows(rows: &[String], text: &str) -> bool {
    rows.iter().any(|r| r.contains(text))
}

/// The terminals of a tab.
fn leaves(view: &WorkspaceView, tab: usize) -> Vec<TerminalId> {
    view.tabs[tab]
        .layout
        .nodes
        .iter()
        .filter_map(|n| match n {
            LayoutNode::Leaf(t) => Some(*t),
            LayoutNode::Split { .. } => None,
        })
        .collect()
}

#[test]
fn the_server_is_the_keepers_child() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let out = server_command(tmp.path(), &runtime)
        .stderr(Stdio::piped())
        .output()
        .expect("run jetty-server");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{said}{}",
        out.status,
        keeper_log(tmp.path())
    );

    let sock = runtime.join("jetty").join("server.sock");
    let stream = connect_at(&sock).expect("the server answers");
    let server_pid = peer_pid(&stream).expect("the server's pid");
    drop(stream);
    let server = Stray::open(server_pid, "jetty-server").expect("the server runs");
    assert!(
        cmdline(server_pid).contains("--foreground --keeper"),
        "a server the keeper started does not register with it: {}",
        cmdline(server_pid)
    );
    let keeper_pid = keeper_pid(tmp.path());
    let keeper = keeper_pid.and_then(|pid| Stray::open(pid, "jetty-keeper"));
    assert_eq!(
        Some(parent_of(server_pid)),
        keeper_pid,
        "the server's parent is not the keeper; {}",
        keeper_log(tmp.path())
    );

    // Neither pins the folder `jetty-server` was started in (this test's) for its whole life.
    for (pid, what) in [(server_pid, "server")]
        .into_iter()
        .chain(keeper_pid.map(|p| (p, "keeper")))
    {
        assert_eq!(
            std::fs::read_link(format!("/proc/{pid}/cwd")).expect("read cwd"),
            Path::new("/"),
            "the {what}'s folder"
        );
    }

    // The server holds no terminal: once it stops, the keeper has nothing left and exits, removing its socket.
    assert!(server.stop(LIVENESS), "the server kept running");
    let keeper = keeper.expect("the keeper runs");
    assert!(
        keeper.exits_within(LIVENESS),
        "the keeper kept running after its last server; {}",
        keeper_log(tmp.path())
    );
    assert!(
        !runtime.join("jetty").join("keeper.sock").exists(),
        "keeper.sock is left"
    );
}

#[test]
fn a_missing_keeper_falls_back_to_a_plain_start() {
    // A copy of the server alone in a folder, with nothing else on `PATH`: no keeper to be found.
    let tmp = tempfile::tempdir().expect("tempdir");
    let bin = tmp.path().join("bin");
    std::fs::create_dir(&bin).expect("bin dir");
    let server_exe = bin.join("jetty-server");
    std::fs::copy(env!("CARGO_BIN_EXE_jetty-server"), &server_exe).expect("copy jetty-server");
    let runtime = runtime_dir(tmp.path(), "run");
    let out = server_command_at(&server_exe, tmp.path(), &runtime)
        .env("PATH", &bin)
        .stderr(Stdio::piped())
        .output()
        .expect("run the copied jetty-server");
    let said = String::from_utf8_lossy(&out.stderr);

    let sock = runtime.join("jetty").join("server.sock");
    let server = connect_at(&sock)
        .ok()
        .and_then(|s| peer_pid(&s))
        .and_then(|pid| Stray::open(pid, "jetty-server"));
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{said}",
        out.status
    );
    let server = server.expect("the server answers");
    let server_pid = connect_at(&sock)
        .ok()
        .and_then(|s| peer_pid(&s))
        .expect("its pid");
    assert!(
        !cmdline(server_pid).contains("--keeper"),
        "a plain start asks for a keeper: {}",
        cmdline(server_pid)
    );
    assert_eq!(said.lines().count(), 1, "one warning line; stderr:\n{said}");
    assert!(
        said.contains("jetty-keeper") && said.contains("without the keeper"),
        "the warning names the cause; stderr:\n{said}"
    );
    assert!(keeper_pid(tmp.path()).is_none(), "a keeper started");
    assert!(server.stop(LIVENESS), "the server kept running");
}

#[test]
fn a_start_the_keeper_cannot_take_falls_back_to_a_plain_start() {
    // A keeper answers, but the environment is over the keeper's packet cap, so the start cannot be sent to it.
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let out = server_command(tmp.path(), &runtime)
        .env("JETTY_TEST_BIG", "x".repeat(70 * 1024))
        .stderr(Stdio::piped())
        .output()
        .expect("run jetty-server");
    let said = String::from_utf8_lossy(&out.stderr);

    let sock = runtime.join("jetty").join("server.sock");
    let server = connect_at(&sock)
        .ok()
        .and_then(|s| peer_pid(&s))
        .and_then(|pid| Stray::open(pid, "jetty-server"));
    let keeper = keeper_pid(tmp.path()).and_then(|pid| Stray::open(pid, "jetty-keeper"));
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{said}",
        out.status
    );
    let server = server.expect("the server answers");
    assert_eq!(said.lines().count(), 1, "one warning line; stderr:\n{said}");
    assert!(
        said.contains("without the keeper") && said.contains("byte cap"),
        "the warning names the cause; stderr:\n{said}"
    );
    // The keeper it reached holds nothing and runs no server: it exits once the starter has gone.
    assert!(
        keeper.is_none_or(|k| k.exits_within(LIVENESS)),
        "the keeper kept running; {}",
        keeper_log(tmp.path())
    );
    assert!(server.stop(LIVENESS), "the server kept running");
}

/// Review focus 1 of the keeper plan: the keeper's copy of a master left open keeps a program from its hangup, an
/// invisible process. The program here ignores `SIGHUP` and reads the terminal, as an editor might, in the foreground
/// of the tab's shell: only the terminal's hangup ends it, and that comes only once every copy of the master is
/// closed, the keeper's included.
#[test]
fn ending_a_terminal_hangs_up_its_program_with_a_keeper() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (started, stream) = start(tmp.path(), &runtime, None);

    let mut window = Window::attach(stream);
    window.workspace(|w| !w.tabs.is_empty());
    window.send(&ClientMsg::NewTab { cwd_from: None });
    let view = window.workspace(|w| w.tabs.len() == 2);
    let term = leaves(&view, 1)[0];

    // The keeper holds the new tab's terminal, with its shell's pid (the list R1 added).
    let shell_pid = poll("the keeper holds the new tab", || {
        held(&runtime)
            .into_iter()
            .find(|h| h.terminal == term)
            .map(|h| h.pid)
    });
    assert_eq!(
        parent_of(shell_pid),
        started.server_pid,
        "not the server's shell"
    );
    let shell = Stray::open(shell_pid, "sh").expect("the tab's shell runs");

    window.type_text(term, "sh -c 'trap \"\" HUP; exec cat'\r");
    let cat_pid = poll("the program in the shell's foreground", || {
        child_named(shell_pid, "cat")
    });
    let program = Stray::open(cat_pid, "cat").expect("the program runs");

    window.send(&ClientMsg::CloseTab {
        tab: view.tabs[1].id,
    });
    let hangup = Duration::from_secs(5);
    assert!(shell.exits_within(hangup), "the shell outlived its tab");
    assert!(
        program.exits_within(hangup),
        "the program in the closed tab never got its hangup; {}",
        keeper_log(tmp.path())
    );
    assert!(
        held(&runtime).iter().all(|h| h.terminal != term),
        "the keeper still holds the closed tab"
    );

    // Stopping the server closes the rest in the keeper, which then has nothing left and exits by itself.
    started.stop(tmp.path());
}

/// A window on a fresh server, and its first tab's terminal.
fn first_terminal(stream: Stream) -> (Window, TerminalId) {
    let mut window = Window::attach(stream);
    let view = window.workspace(|w| !w.tabs.is_empty());
    let term = leaves(&view, 0)[0];
    (window, term)
}

/// A window on the server that took the terminals over, showing the workspace that holds `term`.
fn reattach(stream: Stream, term: TerminalId) -> Window {
    let mut window = Window::attach(stream);
    window.workspace(|w| (0..w.tabs.len()).any(|tab| leaves(w, tab).contains(&term)));
    window
}

/// The shell of `term` writes its pid to `<tmp>/<name>`, and is held as a stray.
fn shell_of(window: &Window, term: TerminalId, tmp: &Path, name: &str) -> (u32, Stray) {
    let file = tmp.join(name);
    window.type_text(term, &format!("echo $$ > '{}'\r", file.display()));
    let pid = pid_in(&file);
    let shell = Stray::open(pid, "sh").expect("the shell runs");
    (pid, shell)
}

/// Checks that `term` in `window` still runs the shell `pid`, not a fresh one under the same id: a server that took
/// nothing over issues ids from the start again.
fn same_shell(window: &mut Window, term: TerminalId, pid: u32) {
    window.type_text(term, "echo shell-$$\r");
    let expected = format!("shell-{pid}");
    window.screen(
        term,
        &format!("{expected}, the shell from before the crash"),
        |rows| rows.iter().any(|r| r.trim_end() == expected),
    );
}

/// #372's first condition: a shell is still running, and usable in a new window, after its server was killed.
#[test]
fn a_killed_server_is_replaced_and_its_shell_keeps_running() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut started, stream) = start(tmp.path(), &runtime, None);
    let (window, term) = first_terminal(stream);
    let (shell_pid, shell) = shell_of(&window, term, tmp.path(), "pid");

    let stream = started.crash_server(tmp.path(), &runtime);
    assert!(
        !shell.has_exited(),
        "the shell died with its server; {}",
        keeper_log(tmp.path())
    );

    let mut window = reattach(stream, term);
    same_shell(&mut window, term, shell_pid);
    window.type_text(term, "echo alive-$((1+1))\r");
    window.screen(term, "the shell answers in the new window", |rows| {
        rows.iter().any(|r| r.trim_end() == "alive-2")
    });
    assert!(!shell.has_exited(), "the shell exited");

    started.stop(tmp.path());
    assert!(
        shell.exits_within(LIVENESS),
        "the shell outlived its server"
    );
}

/// ADR-0037 names a panic first among the crashes the keeper survives. A router panic no terminal is blamed for (here
/// a new tab's start, through the `test-hooks` trigger) leaves every terminal to the keeper, unended, and the server
/// exits at once; the keeper restarts it, and the new server takes the shell over: the same process, still usable.
#[test]
fn a_router_panic_keeps_running_programs() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let trigger = tmp.path().join("panic-now");
    let env = [("JETTY_TEST_PANIC_FILE", trigger.as_os_str())];
    let (mut started, stream) = start_with(tmp.path(), &runtime, None, &env);
    let (window, term) = first_terminal(stream);
    let (shell_pid, shell) = shell_of(&window, term, tmp.path(), "pid");

    std::fs::write(&trigger, b"").expect("arm the panic");
    window.send(&ClientMsg::NewTab { cwd_from: None });
    assert!(
        started.server.exits_within(LIVENESS),
        "the server outlived its panic; {}",
        server_log(tmp.path())
    );
    assert!(!trigger.exists(), "the panic was never triggered");
    let stream = started.replacement(tmp.path(), &runtime);
    assert!(
        !shell.has_exited(),
        "the shell died with its server; {}{}",
        server_log(tmp.path()),
        keeper_log(tmp.path())
    );
    assert!(
        server_log(tmp.path()).contains("leaving every terminal to the keeper"),
        "{}",
        server_log(tmp.path())
    );

    let mut window = reattach(stream, term);
    same_shell(&mut window, term, shell_pid);

    started.stop(tmp.path());
    assert!(
        shell.exits_within(LIVENESS),
        "the shell outlived its server"
    );
}

/// Logout, with the keeper's `SIGTERM` first: the server then ends, and no server will follow it. A keeper that holds
/// terminals with no server and restarts stopped lets every terminal go (each program gets its hangup) and exits:
/// it never keeps programs nobody can reach.
#[test]
fn after_sigterm_a_keeper_left_without_a_server_lets_its_terminals_go() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (started, stream) = start(tmp.path(), &runtime, None);
    let (window, term) = first_terminal(stream);
    let (_, shell) = shell_of(&window, term, tmp.path(), "pid");

    started.keeper.term();
    poll("the keeper saw its SIGTERM", || {
        keeper_log(tmp.path()).contains("SIGTERM").then_some(())
    });
    started.kill_server();
    assert!(
        started.keeper.exits_within(LIVENESS),
        "the keeper kept running; {}",
        keeper_log(tmp.path())
    );
    assert!(
        shell.exits_within(LIVENESS),
        "the shell never got its hangup"
    );
}

/// The numbers of the `tick <n>` rows of `rows`.
fn ticks(rows: &[String]) -> impl Iterator<Item = u64> + '_ {
    rows.iter()
        .filter_map(|r| r.trim_end().strip_prefix("tick ")?.parse().ok())
}

/// The counter the fast writer last wrote to `file`, once the line is whole.
fn counter_in(file: &Path) -> Option<u64> {
    std::fs::read_to_string(file)
        .ok()?
        .strip_suffix('\n')?
        .parse()
        .ok()
}

/// How far the fast writer's own counter must move after the kill to prove that it resumed. Once its server is dead
/// and nothing reads the PTY, the writer can only fill what the kernel buffers: the PTY's flip buffers (64 KiB,
/// `TTYB_DEFAULT_MEM_LIMIT`) and the master's line discipline buffer (4 KiB). At these counts a line `tick N\r\n` is
/// at least 11 bytes, so the buffers hold at most about 6,300 ticks, and the file lags the writer by under 1,000 more.
/// 20,000 is three times what the buffers could absorb: reaching it needs a reader, the server that took over.
const RESUMED: u64 = 20_000;

/// Review focus 2 of the keeper plan: a program writing as fast as it can when its server is killed blocks on the
/// full PTY (the keeper holds a copy of the master but never reads it), and resumes once the new server reads it.
/// Its progress is read from its own counter, not the screen: the screen only shows what a server has read, and the
/// buffers alone hold thousands of ticks past the last one shown before the kill.
#[test]
fn a_fast_writer_resumes_after_a_crash() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut started, stream) = start(tmp.path(), &runtime, None);
    let (window, term) = first_terminal(stream);
    let (_, shell) = shell_of(&window, term, tmp.path(), "pid");

    // Every 1,000th tick also goes to a file, in one write, so a read sees the whole number or none.
    let count = tmp.path().join("count");
    window.type_text(
        term,
        &format!(
            "i=0; while :; do i=$((i+1)); echo tick $i; \
             [ $((i % 1000)) -eq 0 ] && echo $i > '{}'; done\r",
            count.display()
        ),
    );
    poll("the writer counts past 1000", || {
        counter_in(&count).filter(|&n| n >= 1000)
    });

    started.kill_server();
    // Read once the server is dead: from here on only the buffers take the writer's output until a server reads.
    let at_kill = poll("the writer's counter", || counter_in(&count));
    let stream = started.replacement(tmp.path(), &runtime);
    assert!(!shell.has_exited(), "the writer died with its server");
    let target = at_kill + RESUMED;
    let deadline = Instant::now() + LIVENESS;
    let mut last = at_kill;
    while last <= target {
        assert!(
            Instant::now() < deadline,
            "the writer's counter stopped at {last}, short of {target} (at the kill: {at_kill}): it never resumed"
        );
        thread::sleep(Duration::from_millis(20));
        last = counter_in(&count).unwrap_or(last);
    }

    // The new window shows its live output: ticks the buffers could not have held at the kill.
    let mut window = reattach(stream, term);
    window.screen(
        term,
        "the window shows ticks written after the takeover",
        |rows| ticks(rows).any(|n| n > target),
    );

    started.stop(tmp.path());
    assert!(
        shell.exits_within(LIVENESS),
        "the writer outlived its server"
    );
}

/// The exit code a terminal's process left in a line `terminal exited terminal=<term> code=<code>` of the server's
/// debug log.
fn logged_exit(log: &str, term: TerminalId) -> Option<String> {
    let id = format!("terminal={}", term.0);
    log.lines()
        .filter(|l| l.contains("terminal exited"))
        .find(|l| l.split_whitespace().any(|w| w == id))?
        .split_whitespace()
        .find_map(|w| w.strip_prefix("code=").map(str::to_owned))
}

/// #372's third condition: a taken-over terminal's process is no child of the new server (the keeper, its
/// subreaper, reaps it), so its exit code reaches the server only from the keeper. The window protocol carries no
/// exit code for a terminal that ended (its Recently closed entry has none): the server's own debug log line for the
/// exit, where every ended terminal's code is reported, is where the test reads it.
#[test]
fn exit_in_a_taken_over_terminal_reports_its_code() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut started, stream) = start(tmp.path(), &runtime, Some("debug"));
    let (window, term) = first_terminal(stream);
    let (shell_pid, shell) = shell_of(&window, term, tmp.path(), "pid");

    let stream = started.crash_server(tmp.path(), &runtime);
    let mut window = reattach(stream, term);
    same_shell(&mut window, term, shell_pid);
    window.type_text(term, "exit 7\r");
    assert!(shell.exits_within(LIVENESS), "the shell did not exit");
    let code = poll("the server logs the terminal's exit", || {
        logged_exit(&server_log(tmp.path()), term)
    });
    assert_eq!(
        code,
        "Some(7)",
        "the exit code that reached the server; {}",
        keeper_log(tmp.path())
    );

    started.stop(tmp.path());
}

/// #372's full-screen program: one that switched to the alternate screen keeps running through the crash, redraws on
/// the `SIGWINCH` the takeover sends it, and still reads what is typed. Its alternate screen is not kept: a terminal
/// taken over starts blank at default modes (ADR-0037, step 3).
#[test]
fn a_full_screen_program_redraws_and_stays_usable_after_a_crash() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut started, stream) = start(tmp.path(), &runtime, None);
    let (mut window, term) = first_terminal(stream);

    // Each `SIGWINCH` is counted in a file too, so the takeover's is seen before any window could resize it. The
    // shell runs a trap only between commands, never inside `read`, so a background reader reads (from the
    // terminal, through fd 3: a background list's input is otherwise `/dev/null`) while the program waits, as a
    // full-screen program polls its input and its signals at once.
    let dir = tmp.path();
    let script = dir.join("full-screen.sh");
    std::fs::write(
        &script,
        r#"dir=$1
printf '\033[?1049h'
trap 'echo REDRAWN; echo winch >> "$dir/winch"' WINCH
echo $$ > "$dir/program.pid"
exec 3<&0
while IFS= read -r line; do echo "got:$$:$line"; done <&3 &
reader=$!
echo READY
while kill -0 "$reader" 2>/dev/null; do wait "$reader"; done
"#,
    )
    .expect("write the script");
    window.type_text(
        term,
        &format!("sh '{}' '{}'\r", script.display(), dir.display()),
    );
    let pid = pid_in(&dir.join("program.pid"));
    let program = Stray::open(pid, "sh").expect("the program runs");
    window.screen(term, "the program is ready", |rows| shows(rows, "READY"));
    let winches = || std::fs::read_to_string(dir.join("winch")).map_or(0, |w| w.lines().count());
    let before = winches();

    let stream = started.crash_server(tmp.path(), &runtime);
    assert!(!program.has_exited(), "the program died with its server");
    poll("the takeover's SIGWINCH reaches the program", || {
        (winches() > before).then_some(())
    });

    let mut window = reattach(stream, term);
    window.screen(term, "the program redraws on the new screen", |rows| {
        shows(rows, "REDRAWN")
    });
    window.type_text(term, "hello-again\r");
    window.screen(term, "the same program echoes a typed line", |rows| {
        shows(rows, &format!("got:{pid}:hello-again"))
    });
    assert!(!program.has_exited(), "the program exited");

    started.stop(tmp.path());
    assert!(
        program.exits_within(LIVENESS),
        "the program outlived its server"
    );
}
