//! A server killed with `SIGKILL`, or one whose router panicked, is replaced by the keeper at once, and the new
//! server takes the terminals over (ADR-0037, #372): their programs keep running, and are usable in a new window.
//!
//! Sandboxed (see `support`): the keeper and the server can never reach the user's own. Each test stops the server
//! it caused and checks that the keeper then exits by itself; anything still running at a panic is killed.
#![allow(clippy::expect_used)]

mod support;

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use jetty_protocol::{AttachTo, ClientMsg, ServerMsg, TerminalId};
use support::keeper::*;
use support::{Stray, keeper_log, require_keeper, runtime_dir};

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

/// A program writing as fast as it can when its server is killed blocks on the full PTY (the keeper holds a copy of the
/// master but never reads it), and resumes once the new server reads it. Its progress is read from its own counter, not
/// the screen: the screen only shows what a server has read, and the buffers alone hold thousands of ticks past the
/// last one shown before the kill.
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

/// A tab killed the moment it shows (#604 f): the server registered the tab's terminal with the keeper as it started
/// it, so a server killed as soon as a window shows the tab leaves it to the keeper, and the next server takes it over
/// with its shell still the keeper's child. Where it lands depends on timing: layouts save [`SAVE_DELAY`] (1 s) after
/// a change, so a kill that beats the save leaves the terminal unsaved, and an unsaved terminal goes to the "Recovered"
/// workspace (ADR-0037), the usual case; one that the save beat is in tab 1 of the workspace it was made in. Either is
/// right; in neither, the tab was lost.
///
/// [`SAVE_DELAY`]: https://github.com/ben-page/jetty/blob/main/crates/jetty-server/src/layout_saver.rs
#[test]
fn a_tab_killed_the_moment_it_shows_is_taken_over() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (mut started, stream) = start(tmp.path(), &runtime, None);
    let (mut window, _first) = first_terminal(stream);

    window.send(&ClientMsg::NewTab { cwd_from: None });
    let before = window.workspace(|w| w.tabs.len() == 2);
    let term = leaves(&before, 1)[0];
    let stream = started.crash_server(tmp.path(), &runtime);

    // The new server shows its default workspace; the terminal is in it (saved in time) or in the detached
    // "Recovered" workspace, which the window then switches to.
    let mut window = Window::attach(stream);
    let deadline = Instant::now() + LIVENESS;
    let mut switched = false;
    let found = loop {
        match window.next(deadline) {
            Ok(ServerMsg::Workspace(w))
                if (0..w.tabs.len()).any(|tab| leaves(&w, tab).contains(&term)) =>
            {
                break w;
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
            Err(e) => panic!(
                "the killed tab's terminal is in no workspace: {e}; {}",
                keeper_log(tmp.path())
            ),
        }
    };
    if &*found.name == "Recovered" {
        assert!(
            !switched || found.id != before.id,
            "a recovered tab is in its own workspace"
        );
    } else {
        assert_eq!(found.id, before.id, "the tab is in the wrong workspace");
        assert!(leaves(&found, 1).contains(&term), "the tab is not tab 1");
    }
    let (shell_pid, shell) = shell_of(&window, term, tmp.path(), "pid");
    assert_eq!(
        try_parent_of(shell_pid),
        Some(started.keeper_pid),
        "the tab's shell is not the keeper's child, so it is not the one from before the kill; {}",
        keeper_log(tmp.path())
    );

    started.stop(tmp.path());
    assert!(
        shell.exits_within(LIVENESS),
        "the shell outlived its server"
    );
}
