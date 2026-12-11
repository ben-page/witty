//! A server started the usual way (no `--foreground`) runs as the keeper's child (ADR-0037, #372): `jetty-server`
//! asks the keeper to start it, starting the keeper first when none runs. That server registers each terminal with
//! the keeper, and ending a terminal closes the keeper's copy, so its program gets its hangup.
//!
//! Sandboxed (see `support`): the keeper and the server can never reach the user's own. The test stops the server
//! it caused and checks that the keeper then exits by itself; anything still running at a panic is killed.
#![allow(clippy::expect_used)]

mod support;

use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, unbounded};
use jetty_platform::{
    Stream, connect_at, keeper_socket_in, peer_pid, recv_with_fds, send_with_fds, seq_connect_at,
    wait_readable,
};
use jetty_protocol::keeper::{
    FromKeeper, HeldTerminal, KEEPER_MAX_PACKET, KEEPER_PROTO, Role, ToKeeper, decode, encode,
};
use jetty_protocol::{
    AttachTo, ClientMsg, FrameReader, LayoutNode, PROTO_VERSION, ServerMsg, TerminalId, WireText,
    WorkspaceView, write_client_msg,
};
use support::{
    Stray, keeper_log, keeper_pid, require_keeper, runtime_dir, server_command, server_command_at,
};

/// How long each step waits.
const LIVENESS: Duration = Duration::from_secs(12);

/// Process `pid`'s parent, from `/proc/<pid>/stat` (its fourth field, after the parenthesised name, which may
/// itself hold spaces or parentheses).
fn parent_of(pid: u32) -> u32 {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("read stat");
    let (_, rest) = stat.rsplit_once(')').expect("stat has a name");
    rest.split_whitespace()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .expect("stat has a parent")
}

/// Process `pid`'s command line, its arguments joined by spaces.
fn cmdline(pid: u32) -> String {
    std::fs::read(format!("/proc/{pid}/cmdline")).map_or_else(
        |_| String::new(),
        |b| String::from_utf8_lossy(&b).replace('\0', " "),
    )
}

/// The first child of `parent` named `name`, from `/proc`.
fn child_named(parent: u32, name: &str) -> Option<u32> {
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|e| {
        let pid: u32 = e.file_name().to_str()?.parse().ok()?;
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        (comm.trim_end() == name && parent_of(pid) == parent).then_some(pid)
    })
}

/// Polls `find` until it gives a value, failing with `what` after [`LIVENESS`].
fn poll<T>(what: &str, mut find: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + LIVENESS;
    loop {
        if let Some(v) = find() {
            return v;
        }
        assert!(Instant::now() < deadline, "{what}: not within {LIVENESS:?}");
        thread::sleep(Duration::from_millis(20));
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
/// it not reading.
struct Window {
    stream: Arc<Stream>,
    msgs: Receiver<ServerMsg>,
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

    fn send(&self, msg: &ClientMsg) {
        write_client_msg(&mut &*self.stream, msg).expect("send to the server");
    }

    /// The first workspace view that `cond` holds for.
    fn workspace(&self, cond: impl Fn(&WorkspaceView) -> bool) -> WorkspaceView {
        let deadline = Instant::now() + LIVENESS;
        loop {
            match self.msgs.recv_deadline(deadline) {
                Ok(ServerMsg::Workspace(w)) if cond(&w) => return w,
                Ok(_) => {}
                Err(e) => panic!("no such workspace view: {e}"),
            }
        }
    }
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
    // The user's login shell comes before `$SHELL`: the setting names the shell outright.
    let config = tmp.path().join("config").join("jetty");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::write(config.join("config.toml"), "shell = [\"/bin/sh\"]\n").expect("config.toml");
    let out = server_command(tmp.path(), &runtime)
        .stderr(Stdio::piped())
        .output()
        .expect("run jetty-server");
    assert!(
        out.status.success(),
        "exited with {}; stderr:\n{}{}",
        out.status,
        String::from_utf8_lossy(&out.stderr),
        keeper_log(tmp.path())
    );
    let stream =
        connect_at(&runtime.join("jetty").join("server.sock")).expect("the server answers");
    let server_pid = peer_pid(&stream).expect("the server's pid");
    let server = Stray::open(server_pid, "jetty-server").expect("the server runs");
    let keeper = keeper_pid(tmp.path())
        .and_then(|pid| Stray::open(pid, "jetty-keeper"))
        .expect("the keeper runs");

    let window = Window::attach(stream);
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
    assert_eq!(parent_of(shell_pid), server_pid, "not the server's shell");
    let shell = Stray::open(shell_pid, "sh").expect("the tab's shell runs");

    window.send(&ClientMsg::Text {
        term,
        text: WireText::cut("sh -c 'trap \"\" HUP; exec cat'\r"),
    });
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
    assert!(server.stop(LIVENESS), "the server kept running");
    assert!(
        keeper.exits_within(LIVENESS),
        "the keeper kept running after its last server; {}",
        keeper_log(tmp.path())
    );
}
