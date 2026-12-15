//! What a crashed server leaves with the keeper at the two edges of a terminal's life (ADR-0037, #439, #604): one whose
//! program exits while no server runs, and one registered the instant its server died.
//!
//! The moments are the test build's triggers (`test-hooks`): a file that holds the next server's start, and one that
//! has the server kill itself as a `Register` returns.
//!
//! Sandboxed (see `support`): the keeper and the server can never reach the user's own. Each test stops the server
//! it caused and checks that the keeper then exits by itself; anything still running at a panic is killed.
#![allow(clippy::expect_used)]

mod support;

use jetty_protocol::ClientMsg;
use support::keeper::*;
use support::{Stray, keeper_log, require_keeper, runtime_dir};

/// A terminal whose program exits after its server crashed and before the next one takes it: the keeper keeps the
/// exit, and the next server leaves its tab closed, logging its code, and takes the other terminal over.
#[test]
fn an_orphan_that_exits_before_a_server_takes_it_is_closed_at_the_next_start() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let hold = tmp.path().join("hold-start");
    let env = [("JETTY_TEST_HOLD_START", hold.as_os_str())];
    let (mut started, stream) = start_with(tmp.path(), &runtime, None, &env);
    let (mut window, first) = first_terminal(stream);
    let (first_pid, first_shell) = shell_of(&window, first, tmp.path(), "first.pid");

    window.send(&ClientMsg::NewTab { cwd_from: None });
    let view = window.workspace(|w| w.tabs.len() == 2);
    let second = leaves(&view, 1)[0];
    // One line, so once its pid is in the file the shell has read all of it: none of it is lost with the server.
    let (pid_file, go) = (tmp.path().join("second.pid"), tmp.path().join("go"));
    window.type_text(
        second,
        &format!(
            "echo $$ > '{}'; while [ ! -e '{}' ]; do sleep 0.1; done; exit 7\r",
            pid_file.display(),
            go.display()
        ),
    );
    let second_shell = Stray::open(pid_in(&pid_file), "sh").expect("the second shell runs");
    poll("the saved layouts name both terminals", || {
        let saved = saved_terminals(tmp.path());
        (saved.contains(&first) && saved.contains(&second)).then_some(())
    });

    std::fs::write(&hold, b"").expect("hold the next start");
    started.kill_server();
    // The keeper has then handled the crash, and no server is connected to it.
    poll("the next server's start holds", || {
        server_log(tmp.path())
            .contains("the start holds")
            .then_some(())
    });
    assert!(
        !second_shell.has_exited(),
        "the second shell died with its server; {}",
        keeper_log(tmp.path())
    );
    std::fs::write(&go, b"").expect("let the second shell exit");
    poll("the keeper keeps the second shell's exit", || {
        keeper_log(tmp.path())
            .contains("its exit is kept for the next server")
            .then_some(())
    });
    std::fs::remove_file(&hold).expect("release the start");
    let stream = started.replacement(tmp.path(), &runtime);

    let mut window = Window::attach(stream);
    let view = window.workspace(|w| !w.tabs.is_empty());
    let shown: Vec<_> = (0..view.tabs.len())
        .flat_map(|tab| leaves(&view, tab))
        .collect();
    assert_eq!(
        shown,
        [first],
        "the terminals shown after the restart; {}{}",
        server_log(tmp.path()),
        keeper_log(tmp.path())
    );
    same_shell(&mut window, first, first_pid);
    let log = server_log(tmp.path());
    assert_eq!(
        logged_code(
            &log,
            "the keeper reported a terminal ended during the restart",
            second
        )
        .as_deref(),
        Some("Some(7)"),
        "the exit the next server was told; {log}"
    );

    started.stop(tmp.path());
    assert!(
        first_shell.exits_within(LIVENESS),
        "the first shell outlived its server"
    );
}

/// A server killed as the `Register` of a new terminal returns, before any window saw the tab: the `Register` is in the
/// keeper's socket by then (#604), so the next server takes the terminal over, with its shell still the keeper's child.
/// The trigger parks the link's writer thread while it is armed, so a `Register` left to the writer never arrives. No
/// save can have named the terminal, so it is in "Recovered".
#[test]
fn a_terminal_registered_the_instant_its_server_dies_is_taken_over() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let kill = tmp.path().join("kill-now");
    let env = [("JETTY_TEST_KILL_AFTER_REGISTER", kill.as_os_str())];
    let (mut started, stream) = start_with(tmp.path(), &runtime, None, &env);
    let (window, first) = first_terminal(stream);
    // With the first terminal's workspace saved, the next server starts no terminal of its own, so one the first
    // view did not have is the one registered last.
    poll("the saved layouts name the first terminal", || {
        (saved_terminals(tmp.path()) == [first]).then_some(())
    });

    std::fs::write(&kill, b"").expect("arm the kill");
    window.send(&ClientMsg::NewTab { cwd_from: None });
    assert!(
        started.server.exits_within(LIVENESS),
        "the server outlived its kill; {}",
        server_log(tmp.path())
    );
    assert!(!kill.exists(), "the kill was never triggered");
    let stream = started.replacement(tmp.path(), &runtime);

    let mut window = Window::attach(stream);
    let (found, term) = find_terminal(&mut window, tmp.path(), |t| t != first);
    assert_eq!(&*found.name, "Recovered", "where the terminal is");
    let (shell_pid, shell) = shell_of(&window, term, tmp.path(), "pid");
    assert_eq!(
        try_parent_of(shell_pid),
        Some(started.keeper_pid),
        "the shell is not the keeper's child, so it is not the one from before the kill; {}",
        keeper_log(tmp.path())
    );

    started.stop(tmp.path());
    assert!(
        shell.exits_within(LIVENESS),
        "the shell outlived its server"
    );
}
