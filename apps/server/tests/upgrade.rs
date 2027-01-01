//! What an upgrade keeps, end to end (ADR-0037): two `witty-server` processes of this build, the old one started
//! through the keeper as usual and the new one by the starter a newer window runs (`witty-server --take-over`), with
//! protocol clients as the windows. A busy shell keeps running and keeps its screen; a full-screen program keeps its
//! modes and its input; each window is told to relaunch on the workspace it showed; an upgrade that aborts at any
//! stage before `Ready` leaves the old server working; and one that fails after it leaves every program running.
//!
//! Sandboxed (see `support`): the keeper and the servers can never reach the user's own, and the guard kills what
//! the sandbox's keeper started when a test fails. The harness is `support::upgrade`, shared with `take_over.rs`.
//!
//! The tests stay in one file: each runs the same two-server upgrade on that harness, and the helpers here read the
//! screens they all check.
#![allow(clippy::expect_used)]

mod support;

use std::os::unix::fs::DirBuilderExt;

use std::time::{Duration, Instant};

use support::upgrade::window::{Screen, Window};
use support::upgrade::{
    LIVENESS, Listed, listed_servers, listed_takeover_proto, logs, old_server, old_server_with,
    server_at, starter, stdout, upgrade, wait_file, wait_log,
};
use support::{
    Stray, copy_program, held, keeper_log, require_client, require_keeper, runtime_dir,
    server_command_at,
};
use witty_protocol::handoff::TAKEOVER_PROTO;
use witty_protocol::keeper::SERVER_HANDED_OVER;
use witty_protocol::{
    AttachTo, ClientMsg, LayoutNode, MouseMode, ServerMsg, WireText, WorkspaceId,
};
use witty_server_app::takeover_faults::{HOLD_BIND_VAR, HOLD_VAR, PROTO_VAR};

/// The height the busy shell's terminal is given: room for what it prints (some hundreds of counts a second, five
/// or six characters each, wrapping from row to row) for many seconds past the upgrade, so nothing it printed scrolls
/// out of the screen the test reads.
const TALL: u16 = 500;

/// The line the busy shell prints before its counter: the command line shows `$((6*7))`, so only the output matches.
const MARKER: &str = "before-42";

/// What the test writes to the busy shell's terminal while no server reads it.
const PAUSED: &str = "paused";

/// The tokens printed after [`MARKER`]: the counter's `<n>,` wraps from row to row, so the rows below the marker are
/// joined and split at the commas. What follows the last comma (nothing, or a count being drawn) is left out.
fn printed(screen: &Screen) -> Vec<String> {
    let Some(at) = screen.rows.iter().position(|r| r == MARKER) else {
        return Vec::new();
    };
    let joined = screen.rows[at + 1..].concat();
    let mut tokens: Vec<String> = joined.split(',').map(str::to_owned).collect();
    tokens.pop();
    tokens
}

/// How many counts `screen` shows.
fn counts(screen: &Screen) -> usize {
    printed(screen).iter().filter(|t| *t != PAUSED).count()
}

/// `screen` shows the marker, then the counts from 1 rising by one (none lost, none twice), with [`PAUSED`] among
/// them `paused` times.
fn assert_unbroken(screen: &Screen, when: &str, paused: usize) {
    let tokens = printed(screen);
    assert!(
        screen.rows.iter().any(|r| r == MARKER),
        "{when}: no {MARKER}\n{}",
        screen.text()
    );
    let numbers: Vec<String> = tokens.iter().filter(|t| *t != PAUSED).cloned().collect();
    let want: Vec<String> = (1..=numbers.len()).map(|n| n.to_string()).collect();
    assert_eq!(numbers, want, "{when}: the counts\n{}", screen.text());
    assert_eq!(
        tokens.len() - numbers.len(),
        paused,
        "{when}: {PAUSED:?} shown\n{}",
        screen.text()
    );
}

/// Writes `text` to the terminal of shell `pid` as its output: to its standard output, the terminal's other side.
fn write_as_output_of(pid: u32, text: &str) {
    use std::io::Write;
    // `O_NOCTTY`: the terminal does not become this process's own.
    let path = format!("/proc/{pid}/fd/1");
    witty_platform::open_write_no_ctty(std::path::Path::new(&path))
        .and_then(|mut tty| tty.write_all(text.as_bytes()))
        .expect("write to the shell's terminal");
}

/// Waits until the keeper in the sandbox `tmp` logs server `pid`'s exit, and checks that its code says it handed over.
fn assert_exit_says_handed_over(tmp: &std::path::Path, pid: u32) {
    let exited = format!("a server exited pid={pid} ");
    let deadline = Instant::now() + LIVENESS;
    let line = loop {
        let log = keeper_log(tmp);
        if let Some(line) = log.lines().find(|l| l.contains(&exited)) {
            break line.to_owned();
        }
        assert!(Instant::now() < deadline, "no {exited:?} logged; {log}");
        std::thread::sleep(Duration::from_millis(20));
    };
    let code = format!("exit=Code({SERVER_HANDED_OVER})");
    assert!(line.ends_with(&code), "{line}");
}

/// Wait for the tall screen before typing. A resize while the shell draws the wrapped command can leave part
/// of that command on the marker's row, so the test never sees the counter start.
fn start_counter(window: &Window) -> Screen {
    let term = window.first;
    window.send(&ClientMsg::Resize {
        term,
        cols: 80,
        rows: TALL,
        cell_px: None,
    });
    window.wait_screen(term, "the tall screen", |s| {
        s.rows.len() == usize::from(TALL)
    });
    window.type_line(
        "echo \"before-$((6*7))\"; i=0; while :; do i=$((i+1)); printf '%d,' \"$i\"; sleep 0.002; done",
    );
    window.wait_screen(term, "20 counts on the old server", |s| counts(s) >= 20)
}

/// A shell printing a counter is upgraded while it prints, and once the old server has paused its terminal (its
/// window is told `Upgrading` as the upgrade begins, and its `Sync` is answered after the turn that paused) the test
/// writes to that terminal too. On the new server it is the same
/// terminal: the screen's earlier lines are there (the line printed before the loop, and every count printed before
/// the upgrade, in order), the counter goes on rising, and nothing written around the handover is lost or doubled:
/// what was written while no server read the terminal waited in the kernel's buffer and shows once.
#[test]
fn an_upgrade_keeps_a_busy_shell_and_its_screen() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut sandbox, old_pid, old, window) = old_server(tmp.path(), &runtime);
    let keeper = sandbox.keeper();
    let term = window.first;
    let shell = window.shell_pid("shell");
    let before = start_counter(&window);
    assert_unbroken(&before, "before the upgrade", 0);

    let starting = {
        let (tmp, runtime) = (tmp.path().to_path_buf(), runtime.clone());
        std::thread::spawn(move || upgrade(&tmp, &runtime, 1))
    };
    window.wait("Upgrading", |m| matches!(m, ServerMsg::Upgrading));
    window.send(&ClientMsg::Sync { id: 1 });
    window.wait("the pause", |m| matches!(m, ServerMsg::Synced { id: 1 }));
    write_as_output_of(shell, &format!("{PAUSED},"));
    starting.join().expect("the upgrade");
    window.wait("Relaunch", |m| matches!(m, ServerMsg::Relaunch { .. }));
    let last_old = window.screen(term);
    assert!(
        !printed(&last_old).iter().any(|t| t == PAUSED),
        "the old server read what was written after it paused\n{}",
        last_old.text()
    );
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );
    assert_exit_says_handed_over(tmp.path(), old_pid);
    let (_new_pid, new) = server_at(&runtime, Some(old_pid));

    let window = Window::return_to(&runtime, &window);
    assert_eq!(window.first, term, "the terminal kept its id");
    let (_, first) = window.next_update(term, "the terminal's first update on the new server");
    assert!(
        first.rows.iter().any(|r| r == MARKER),
        "the screen's earlier lines are gone\n{}",
        first.text()
    );
    assert!(
        counts(&first) >= counts(&before),
        "counts printed before the upgrade are gone\n{}",
        first.text()
    );
    let goal = counts(&first) + 20;
    let after = window.wait_screen(term, "the counter rising on the new server", |s| {
        counts(s) >= goal
    });
    assert_unbroken(&after, "after the upgrade", 1);
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// A full-screen program (alternate screen, mouse reporting 1000, bracketed paste) is upgraded: the new server's
/// first update of its terminal reports all three modes, and a line typed then reaches the program, `cat`, which
/// prints it back under the terminal's own echo.
#[test]
fn an_upgrade_keeps_a_full_screen_programs_modes() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut sandbox, old_pid, old, window) = old_server(tmp.path(), &runtime);
    let keeper = sandbox.keeper();
    let term = window.first;
    window.type_line("printf '\\033[?1049h\\033[?1000h\\033[?2004h'; cat");
    let full_screen = |s: &Screen| {
        s.modes.alt_screen && s.modes.mouse == MouseMode::Click && s.modes.bracketed_paste
    };
    window.wait_screen(term, "the three modes on the old server", full_screen);

    upgrade(tmp.path(), &runtime, 1);
    window.wait("Relaunch", |m| matches!(m, ServerMsg::Relaunch { .. }));
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );
    let (_new_pid, new) = server_at(&runtime, Some(old_pid));

    let window = Window::return_to(&runtime, &window);
    assert_eq!(window.first, term, "the terminal kept its id");
    let (update, first) = window.next_update(term, "the terminal's first update on the new server");
    assert!(
        update.modes.alt_screen,
        "not on the alternate screen: {:?}",
        update.modes
    );
    assert_eq!(update.modes.mouse, MouseMode::Click, "{:?}", update.modes);
    assert!(update.modes.bracketed_paste, "{:?}", update.modes);
    assert!(full_screen(&first));

    let line = "typed after the upgrade";
    window.type_line(line);
    window.wait_screen(
        term,
        "the typed line, echoed and printed back by cat",
        |s| s.rows.iter().filter(|r| *r == line).count() == 2,
    );
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// With `WITTY_TAKEOVER_FAIL` the new server gives up at each stage in turn. Each time the starter says so, the old
/// server's window is told the upgrade did not happen, and the old server goes on working, not only answering: a line
/// typed reaches its shell, the shell's output reaches the window again, and a new tab opens.
#[test]
fn an_aborted_upgrade_leaves_the_old_server_working() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut sandbox, old_pid, old, window) = old_server(tmp.path(), &runtime);
    let keeper = sandbox.keeper();
    // Each stage types into the tab the stage before opened: its shell works too.
    let mut term = window.first;
    for (opened, stage) in ["hello", "state", "terminals", "restore", "ready"]
        .into_iter()
        .enumerate()
    {
        let out = starter(tmp.path(), &runtime, &[("WITTY_TAKEOVER_FAIL", stage)]);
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
        let answering = witty_platform::connect_at(&support::upgrade::socket(&runtime))
            .ok()
            .and_then(|s| witty_platform::peer_pid(&s));
        assert_eq!(answering, Some(old_pid), "{stage}: another server answers");

        // The shell runs it (the file) and the server reads its output again (the screen).
        let typed = tmp.path().join(format!("typed-{stage}"));
        window.type_into(
            term,
            &format!("echo \"{stage}-$((6*7))\" | tee '{}'", typed.display()),
        );
        wait_file(
            &typed,
            &format!("{stage}-42\n"),
            "the typed line",
            tmp.path(),
        );
        let printed = format!("{stage}-42");
        window.wait_screen(term, &format!("{stage}: the line's output"), |s| {
            s.rows.contains(&printed)
        });

        window.send(&ClientMsg::NewTab { cwd_from: None });
        // The first tab, one per stage before this one, and this one's.
        let tabs = opened + 2;
        let ServerMsg::Workspace(view) = window.wait(
            &format!("{stage}: the new tab"),
            |m| matches!(m, ServerMsg::Workspace(w) if w.tabs.len() == tabs),
        ) else {
            unreachable!("the predicate picked a workspace view")
        };
        let active = usize::try_from(view.active_tab).expect("an index");
        term = view.tabs[active].focused().expect("terminal tab");
        assert_ne!(term, window.first, "{stage}: the new tab is active");
    }
    assert!(old.stop(LIVENESS), "the old server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// The new server installs its shell integration scripts only once it holds the server: an upgrade that aborts
/// leaves the old server's scripts under its shells (a marker line written into one stays), and an upgrade that
/// succeeds replaces them with its own.
#[test]
fn an_aborted_upgrade_leaves_the_old_builds_shell_scripts() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut sandbox, old_pid, old, _window) = old_server(tmp.path(), &runtime);
    let keeper = sandbox.keeper();
    let script = runtime
        .join("witty")
        .join("shell-integration")
        .join("bash")
        .join("witty.bash");
    let installed = std::fs::read_to_string(&script).expect("the old server installed its scripts");
    let marked = format!("{installed}# the old build's\n");
    std::fs::write(&script, &marked).expect("mark the old build's script");

    let out = starter(tmp.path(), &runtime, &[("WITTY_TAKEOVER_FAIL", "restore")]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}{}",
        stdout(&out),
        logs(tmp.path())
    );
    assert!(
        stdout(&out).contains("injected at restore"),
        "{}",
        stdout(&out)
    );
    assert!(
        std::fs::read_to_string(&script).expect("the script") == marked,
        "the aborted upgrade replaced the old build's script"
    );

    upgrade(tmp.path(), &runtime, 1);
    assert!(
        std::fs::read_to_string(&script).expect("the script") == installed,
        "the upgrade that took over did not install its scripts"
    );
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );
    let (_new_pid, new) = server_at(&runtime, Some(old_pid));
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// A new server failing after `Ready` (#512): with `WITTY_TAKEOVER_FAIL=released` it gives up once the old server
/// said `Released`, when the old server has relaunched its windows and exits, so neither serves on. No program is
/// lost: the shell runs on, and within `AWAIT_SERVER` a server answers on the socket (the one the keeper restarts,
/// whichever it saw first, the old server's exit or the failure) and lists the shell's terminal.
#[test]
fn a_new_server_failing_after_ready_leaves_every_program_running() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut sandbox, old_pid, old, window) = old_server(tmp.path(), &runtime);
    let keeper = sandbox.keeper();
    let term = window.first;
    let shell = window.shell_pid("shell");
    let running = witty_platform::ProcessHandle::open(shell).expect("the shell's process");

    let out = starter(tmp.path(), &runtime, &[("WITTY_TAKEOVER_FAIL", "released")]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}{}",
        stdout(&out),
        logs(tmp.path())
    );
    assert!(
        stdout(&out).contains("injected at released"),
        "{}",
        stdout(&out)
    );
    window.wait("Relaunch", |m| matches!(m, ServerMsg::Relaunch { .. }));
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );
    assert_exit_says_handed_over(tmp.path(), old_pid);
    assert!(!running.has_exited(), "the shell exited");

    let (restarted, pid, _) = Window::reconnect(&runtime, &AttachTo::Default, || {});
    assert_ne!(pid, old_pid, "the old server answers");
    let shows_shell = |m: &ServerMsg| {
        matches!(m, ServerMsg::Workspace(view) if view.tabs.iter().any(|tab| {
            tab.nodes().iter().any(|n| matches!(n, LayoutNode::Leaf(t) if *t == term))
        }))
    };
    restarted.wait("the shell's terminal on the restarted server", shows_shell);
    assert!(!running.has_exited(), "the shell exited");
    let server = Stray::open(pid, "witty-server").expect("the restarted server runs");
    assert!(server.stop(LIVENESS), "the restarted server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// A program that does not read its input, with more pasted than its terminal's PTY holds: the paste waits in the old
/// server's writer, which an upgrade would cut off when the old server exits. The old server waits for it, then
/// aborts the upgrade and keeps it; the program, once it reads, gets every byte of it. Once nothing waits, the next
/// upgrade goes through.
#[test]
fn input_a_program_has_not_read_holds_an_upgrade_back() {
    const PASTE: usize = 256 * 1024;
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut sandbox, old_pid, old, window) = old_server(tmp.path(), &runtime);
    let keeper = sandbox.keeper();
    let term = window.first;
    let (go, got) = (tmp.path().join("go"), tmp.path().join("got"));
    // Raw mode: nothing is cut at a line's end. The program reads only once `go` exists.
    window.type_line(&format!(
        "stty raw -echo; echo \"waiting-$((6*7))\"; while [ ! -e '{}' ]; do sleep 0.05; done; head -c {PASTE} > '{}'; \
         stty sane; echo \"read-$((6*7))\"",
        go.display(),
        got.display()
    ));
    window.wait_screen(term, "the program waiting", |s| {
        s.rows.iter().any(|r| r == "waiting-42")
    });
    window.send(&ClientMsg::Text {
        term,
        text: WireText::cut("p".repeat(PASTE)),
    });
    window.send(&ClientMsg::Sync { id: 7 });
    window.wait("the paste handled", |m| {
        matches!(m, ServerMsg::Synced { id: 7 })
    });

    let out = starter(tmp.path(), &runtime, &[]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}{}",
        stdout(&out),
        logs(tmp.path())
    );
    let ServerMsg::UpgradeAborted { text } = window.wait("UpgradeAborted", |m| {
        matches!(m, ServerMsg::UpgradeAborted { .. })
    }) else {
        unreachable!("the predicate picked an UpgradeAborted")
    };
    let text = text.to_string();
    assert!(
        text.contains(&format!("terminal {} has input it has not read", term.0)),
        "{text}"
    );
    assert!(!old.has_exited(), "the old server exited");

    std::fs::write(&go, b"").expect("go");
    // Raw mode wrote no carriage return after the line before: this one starts where that one ended.
    window.wait_screen(term, "the program reading the paste", |s| {
        s.rows.iter().any(|r| r.trim_start() == "read-42")
    });
    let read = std::fs::read(&got).expect("what the program read");
    assert!(
        read.len() == PASTE && read.iter().all(|&b| b == b'p'),
        "the program read {} bytes of {PASTE}",
        read.len()
    );

    upgrade(tmp.path(), &runtime, 1);
    window.wait("Relaunch", |m| matches!(m, ServerMsg::Relaunch { .. }));
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );
    let (_new_pid, new) = server_at(&runtime, Some(old_pid));
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// A server that cannot hand itself over (here its hook socket cannot be bound) tells the keeper so, and the keeper
/// lists it with takeover protocol 0: a newer window offers Restart Now… for it, not an Upgrade… that could only
/// fail. A server that can is listed with the protocol it speaks.
#[test]
fn a_server_that_cannot_hand_over_is_listed_as_such() {
    require_keeper();
    require_client();
    for (blocked, want) in [(true, 0), (false, witty_protocol::handoff::TAKEOVER_PROTO)] {
        let tmp = tempfile::tempdir().expect("tempdir");
        let runtime = runtime_dir(tmp.path(), "run");
        if blocked {
            // A folder where the hook socket goes: it cannot be bound, and the server runs without it.
            let witty = runtime.join("witty");
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&witty)
                .expect("the runtime folder");
            std::fs::create_dir(witty.join("hooks.sock")).expect("a folder in the way");
        }
        let (mut sandbox, old_pid, old, _window) = old_server(tmp.path(), &runtime);
        let keeper = sandbox.keeper();
        let deadline = std::time::Instant::now() + LIVENESS;
        let listed = loop {
            if let Some(listed) = listed_takeover_proto(&runtime, old_pid) {
                break listed;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the server said nothing; {}",
                logs(tmp.path())
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        assert_eq!(listed, want, "hook socket blocked: {blocked}");
        assert!(old.stop(LIVENESS), "the server kept running");
        assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
    }
}

/// A newer build whose server has no client beside it would relaunch the windows as a bare `witty` from `PATH`,
/// which can be the old build. Its starter refuses before the keeper is asked: it exits 1 with a line saying why,
/// and the old server serves on, its windows told nothing.
#[test]
fn a_new_build_without_its_client_does_not_take_over() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut sandbox, old_pid, old, window) = old_server(tmp.path(), &runtime);
    let keeper = sandbox.keeper();
    // This build's server and keeper alone in a folder, linked (the target folder's file system), or copied where
    // it has no hard links: no `witty` beside.
    let bin = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).expect("a folder for the binaries");
    let built = std::path::Path::new(env!("CARGO_BIN_EXE_witty-server"));
    for name in ["witty-server", "witty-keeper"] {
        let (from, to) = (built.with_file_name(name), bin.path().join(name));
        if std::fs::hard_link(&from, &to).is_err() {
            copy_program(&from, &to);
        }
    }
    let out = server_command_at(&bin.path().join("witty-server"), tmp.path(), &runtime)
        .arg("--take-over")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .expect("run the starter");
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}{}",
        stdout(&out),
        logs(tmp.path())
    );
    assert!(
        stdout(&out).contains("no `witty` beside"),
        "{}",
        stdout(&out)
    );
    let told: Vec<_> = window
        .read_for(std::time::Duration::from_millis(500))
        .into_iter()
        .filter(|m| {
            matches!(
                m,
                ServerMsg::Upgrading
                    | ServerMsg::UpgradeAborted { .. }
                    | ServerMsg::Relaunch { .. }
            )
        })
        .collect();
    assert!(told.is_empty(), "the window was told {told:?}");
    let answering = witty_platform::connect_at(&support::upgrade::socket(&runtime))
        .ok()
        .and_then(|s| witty_platform::peer_pid(&s));
    assert_eq!(answering, Some(old_pid), "another server answers");
    assert!(old.stop(LIVENESS), "the old server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// The `Relaunch` each window gets names the workspace it showed (`--attach-workspace <id>`), or the Overview for a
/// window that showed none, and the new client's program. On the new server that workspace has the same id and the
/// same terminal.
#[test]
fn a_relaunch_names_the_workspace_the_window_showed() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut sandbox, old_pid, old, first) = old_server(tmp.path(), &runtime);
    let keeper = sandbox.keeper();
    let second = Window::attach_to(
        &runtime,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
    );
    let overview = Window::connect(&runtime, AttachTo::Overview);
    overview.wait("the Overview", |m| matches!(m, ServerMsg::Overview(_)));
    let shown = |w: &Window| w.workspace.expect("a workspace shown");
    assert_ne!(shown(&first), shown(&second));

    upgrade(tmp.path(), &runtime, 2);
    let relaunch =
        |w: &Window, what: &str| match w.wait(what, |m| matches!(m, ServerMsg::Relaunch { .. })) {
            ServerMsg::Relaunch { exe, args } => (
                exe.to_string(),
                args.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ),
            _ => unreachable!("the predicate picked a Relaunch"),
        };
    let attach = |ws: WorkspaceId| vec!["--attach-workspace".to_owned(), ws.0.to_string()];
    let (exe, args) = relaunch(&first, "the first window's Relaunch");
    assert!(exe.ends_with("/witty"), "{exe}");
    assert_eq!(args, attach(shown(&first)));
    assert_eq!(
        relaunch(&second, "the second window's Relaunch").1,
        attach(shown(&second))
    );
    assert_eq!(
        relaunch(&overview, "the Overview's Relaunch").1,
        ["--overview"]
    );
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );

    let (new_pid, new) = server_at(&runtime, Some(old_pid));
    for before in [&first, &second] {
        let again = Window::attach_to(&runtime, AttachTo::Workspace(shown(before)));
        assert_eq!(
            again.workspace, before.workspace,
            "the workspace kept its id"
        );
        assert_eq!(again.first, before.first, "the workspace kept its terminal");
    }
    // The terminals it took over are its own now: the keeper names the new server as theirs.
    let held = held(&runtime);
    assert_eq!(held.len(), 2, "{held:?}");
    assert!(held.iter().all(|h| h.server == new_pid), "{held:?}");
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// The arguments of the `Relaunch` window `w` reads next.
fn relaunch_args(w: &Window, what: &str) -> Vec<String> {
    match w.wait(what, |m| matches!(m, ServerMsg::Relaunch { .. })) {
        ServerMsg::Relaunch { args, .. } => args.iter().map(ToString::to_string).collect(),
        _ => unreachable!("the predicate picked a Relaunch"),
    }
}

/// The counts a screen that started blank under a running counter shows: every token between its commas but the
/// first (the start of the screen can cut a count) and what follows the last comma; `None` if one is not a number.
fn counts_from_blank(screen: &Screen) -> Option<Vec<u64>> {
    let joined = screen.rows.concat();
    let mut tokens: Vec<&str> = joined.split(',').collect();
    tokens.pop();
    tokens.iter().skip(1).map(|t| t.parse().ok()).collect()
}

/// Waits until the keeper in `runtime` lists server `pid` alone, once it said what it speaks, and fails if it does
/// not within [`LIVENESS`] or lists it as one that cannot hand itself over (takeover protocol 0).
fn assert_listed_alone(runtime: &std::path::Path, pid: u32) {
    let deadline = Instant::now() + LIVENESS;
    let listed = loop {
        let listed = listed_servers(runtime);
        let settled = matches!(listed.as_slice(), [one] if one.pid == pid && !one.build.is_empty());
        if settled || Instant::now() >= deadline {
            break listed;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        matches!(listed.as_slice(), [Listed { pid: p, takeover_proto, .. }] if *p == pid && *takeover_proto != 0),
        "the keeper lists {listed:?}; {}",
        logs(runtime.parent().expect("the sandbox"))
    );
}

/// The first tab's terminal on `window`, a busy counter's taken over at step 3: its screen starts blank (no line
/// from before the upgrade, only counts), and the counter goes on from past `last_old`, rising by one.
fn assert_counting_on_from_blank(window: &Window, last_old: u64) {
    let term = window.first;
    let (_, first) = window.next_update(term, "the terminal's first update on the new server");
    assert!(
        first
            .rows
            .iter()
            .all(|r| r.chars().all(|c| c.is_ascii_digit() || c == ',')),
        "the screen did not start blank (step 3)\n{}",
        first.text()
    );
    let after = window.wait_screen(term, "the counter on the new server", |s| {
        counts_from_blank(s).is_some_and(|c| c.len() >= 20)
    });
    let counted = counts_from_blank(&after).expect("counts");
    assert!(
        counted[0] > last_old,
        "the counter started over: {} after {last_old}\n{}",
        counted[0],
        after.text()
    );
    assert!(
        counted.windows(2).all(|w| w[1] == w[0] + 1),
        "the counts are not unbroken\n{}",
        after.text()
    );
}

/// A step-3 upgrade (ADR-0055, "processes only"): the new server speaks another takeover version
/// (`WITTY_TAKEOVER_PROTO`), so the old server refuses it the state part. A window that attaches while the old server
/// holds after `Hello` (`WITTY_TAKEOVER_HOLD`) waits, and is relaunched with the other, plain as it attached (#580):
/// on the new server it waits for the other window's return (the reattach hold), then opens a workspace of its own.
/// The new server waits to bind until the relaunched window has tried once. The old server may still have the
/// connection queued when it exits, cutting it before `Welcome`, or the window may find nothing listening.
/// The window retries without starting a server, as witty-ui does. The keeper then lists the new server
/// alone, and the busy shell runs on in it: the same process, counting on, its screen blank before what it printed
/// since.
#[test]
fn a_step_3_upgrade_keeps_every_program_and_a_window_attaching_meanwhile_starts_no_server() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let hold = tmp.path().join("hold");
    let held_at = hold.to_str().expect("a UTF-8 path");
    let (mut sandbox, old_pid, old, a) =
        old_server_with(tmp.path(), &runtime, &[(HOLD_VAR, held_at)]);
    let keeper = sandbox.keeper();
    let term = a.first;
    let shell = a.shell_pid("shell");
    let before = start_counter(&a);
    assert_unbroken(&before, "before the upgrade", 0);
    let shown = a.workspace.expect("a workspace shown");

    let starting = {
        let (tmp, runtime) = (tmp.path().to_path_buf(), runtime.clone());
        std::thread::spawn(move || {
            let speaks = (TAKEOVER_PROTO + 1).to_string();
            let bind = tmp.join("bind");
            starter(
                &tmp,
                &runtime,
                &[
                    (PROTO_VAR, speaks.as_str()),
                    (HOLD_BIND_VAR, bind.to_str().expect("a UTF-8 path")),
                ],
            )
        })
    };
    a.wait("Upgrading", |m| matches!(m, ServerMsg::Upgrading));
    let b = Window::connect(&runtime, AttachTo::Default);
    wait_log(
        tmp.path(),
        "a window attaches during an upgrade; it waits",
        "the second window",
    );
    std::fs::write(&hold, b"").expect("the hold file");

    assert_eq!(
        relaunch_args(&b, "the second window's Relaunch"),
        Vec::<String>::new(),
        "a plain attach is relaunched plain"
    );
    drop(b);
    let (b, new_pid, missed) = Window::reconnect(&runtime, &AttachTo::Default, || {
        std::fs::write(tmp.path().join("bind"), b"").expect("let the new server bind");
    });
    assert_ne!(new_pid, old_pid);
    // The relaunch came before the new server listened: it was cut in the old server's queue, or found nothing
    // listening, and reached the new server without starting one.
    assert!(
        missed.refused + missed.cut > 0,
        "the relaunch found the new server at once: {missed:?}; {}",
        logs(tmp.path())
    );
    assert_eq!(
        relaunch_args(&a, "the first window's Relaunch"),
        ["--attach-workspace".to_owned(), shown.0.to_string()]
    );
    let last_old = printed(&a.screen(term))
        .iter()
        .filter_map(|t| t.parse::<u64>().ok())
        .max()
        .expect("counts on the old server");
    let out = starting.join().expect("the starter");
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
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );
    let new = Stray::open(new_pid, "witty-server").expect("the new server runs");

    assert_listed_alone(&runtime, new_pid);
    let running = witty_platform::ProcessHandle::open(shell).expect("the shell's process");
    assert!(!running.has_exited(), "the shell exited");

    let window = Window::return_to(&runtime, &a);
    assert_eq!(window.first, term, "the terminal kept its id");
    // The plain attach waited for that return, so it took no workspace a relaunched window comes back to.
    b.wait(
        "the second window's own workspace",
        |m| matches!(m, ServerMsg::Workspace(w) if w.id != shown && !w.tabs.is_empty()),
    );
    assert_counting_on_from_blank(&window, last_old);
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}

/// Output a program's terminal gets while the old server's readers are paused (#512): the old server holds the
/// upgrade after `Hello` (`WITTY_TAKEOVER_HOLD`) until the test has written it, so it lands while no server reads the
/// terminal. It waits in the kernel's buffer, and the new server shows it once.
#[test]
fn output_written_while_the_readers_are_paused_arrives_once() {
    const WRITTEN: &str = "marker-paused";
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let hold = tmp.path().join("hold");
    let held_at = hold.to_str().expect("a UTF-8 path");
    let (mut sandbox, old_pid, old, window) =
        old_server_with(tmp.path(), &runtime, &[(HOLD_VAR, held_at)]);
    let keeper = sandbox.keeper();
    let term = window.first;
    let shell = window.shell_pid("shell");

    let starting = {
        let (tmp, runtime) = (tmp.path().to_path_buf(), runtime.clone());
        std::thread::spawn(move || upgrade(&tmp, &runtime, 1))
    };
    window.wait("Upgrading", |m| matches!(m, ServerMsg::Upgrading));
    window.send(&ClientMsg::Sync { id: 1 });
    window.wait("the pause", |m| matches!(m, ServerMsg::Synced { id: 1 }));
    let meanwhile = window.read_for(Duration::from_secs(1));
    assert!(
        !meanwhile.iter().any(|m| matches!(
            m,
            ServerMsg::Relaunch { .. } | ServerMsg::UpgradeAborted { .. }
        )),
        "the old server did not hold the upgrade: {meanwhile:?}"
    );
    write_as_output_of(shell, &format!("\n{WRITTEN}\n"));
    std::fs::write(&hold, b"").expect("the hold file");
    starting.join().expect("the upgrade");
    window.wait("Relaunch", |m| matches!(m, ServerMsg::Relaunch { .. }));
    assert!(
        !window.screen(term).rows.iter().any(|r| r == WRITTEN),
        "the old server read what was written after it paused\n{}",
        window.screen(term).text()
    );
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );
    let (_new_pid, new) = server_at(&runtime, Some(old_pid));

    let window = Window::return_to(&runtime, &window);
    assert_eq!(window.first, term, "the terminal kept its id");
    window.wait_screen(term, "what was written during the pause", |s| {
        s.rows.iter().any(|r| r == WRITTEN)
    });
    // A line typed and answered after it: anything the new server read twice would show by then.
    window.type_line("echo \"after-$((6*7))\"");
    let after = window.wait_screen(term, "a line typed after the upgrade", |s| {
        s.rows.iter().any(|r| r == "after-42")
    });
    assert_eq!(
        after.rows.iter().filter(|r| *r == WRITTEN).count(),
        1,
        "what was written during the pause, shown\n{}",
        after.text()
    );
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}
