//! Which systemd units the server, the keeper and the terminals' programs run in, and what that does to how long they
//! live. A program the kernel kills for memory ends alone: the server, the keeper, the other terminals and the
//! program's own shell run on, though they were all started from one unit that such a kill stops whole. Stopping that
//! unit ends none of them either, and a program lives as long as it would without scopes.
//!
//! On the real systemd user manager, so ignored: `scripts/check-ignored.sh systemd` runs them. Sandboxed (see
//! `support`), and `TestUnit` changes no unit but the test's own.
#![allow(clippy::expect_used)]

mod support;

use std::time::Duration;

use support::keeper::*;
use support::systemd::*;
use support::{Stray, keeper_pid, require_keeper, runtime_dir};
use witty_protocol::ClientMsg;

#[test]
#[ignore = "needs a systemd user manager with the memory controller that counts memory kills (systemd 259)"]
fn a_memory_kill_in_one_terminal_leaves_the_server_and_the_others_running() {
    require_keeper();
    require_memory_kills();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (started, stream, test_unit) = start_in_unit(tmp.path(), &runtime, &[]);
    let (mut window, a) = first_terminal(stream);
    let (pid_a, shell_a) = shell_of(&window, a, tmp.path(), "a.pid");
    window.send(&ClientMsg::NewTab { cwd_from: None });
    let view = window.workspace(|w| w.tabs.len() == 2);
    let b = leaves(&view, 1)[0];
    let (_, shell_b) = shell_of(&window, b, tmp.path(), "b.pid");

    // Whichever unit that is, so the test means the same however terminals are placed.
    let limited = unit_of(pid_a);
    test_unit.limit_memory(&limited);
    // `tail` keeps all it reads, as it finds no line end. It stops at 512 MiB if nothing kills it.
    window.type_text(
        a,
        "head -c 512M /dev/zero | tail > /dev/null; echo \"ended-$?\"\r",
    );
    wait_for_memory_kill(&limited);

    let log = unit_log(&limited);
    assert!(!started.server.has_exited(), "the server ended; {log}");
    assert!(!started.keeper.has_exited(), "the keeper ended; {log}");
    assert!(!shell_b.has_exited(), "the other terminal ended; {log}");
    assert!(
        !shell_a.has_exited(),
        "the shell that ran the program ended; {log}"
    );
    window.type_text(b, "echo alive-$((1+1))\r");
    window.screen(b, "the other terminal answers", |rows| {
        rows.iter().any(|r| r.trim_end() == "alive-2")
    });
    // Only the shown tab's screen is sent.
    window.send(&ClientMsg::SelectTab {
        tab: view.tabs[0].id,
    });
    window.screen(a, "the program was killed", |rows| {
        rows.iter().any(|r| r.trim_end() == "ended-137")
    });

    started.stop(tmp.path());
}

#[test]
#[ignore = "needs a systemd user manager and cgroup v2"]
fn the_server_outlives_the_unit_it_was_started_in() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (started, stream, test_unit) = start_in_unit(tmp.path(), &runtime, &[STAYS]);
    let (mut window, term) = first_terminal(stream);
    let (_, shell) = shell_of(&window, term, tmp.path(), "shell.pid");
    let unit = unit_of(started.server_pid);
    assert_eq!(unit, unit_of(started.keeper_pid), "the keeper's unit");
    assert!(
        unit.starts_with("witty-server-"),
        "the server runs in {unit}"
    );

    test_unit.stop();

    assert!(!started.server.has_exited(), "the server ended");
    assert!(!started.keeper.has_exited(), "the keeper ended");
    assert!(!shell.has_exited(), "the shell ended");
    window.type_text(term, "echo alive-$((1+1))\r");
    window.screen(term, "the terminal answers", |rows| {
        rows.iter().any(|r| r.trim_end() == "alive-2")
    });

    started.stop(tmp.path());
}

/// The starter then places the server itself.
#[test]
#[ignore = "needs a systemd user manager and cgroup v2"]
fn a_server_without_a_keeper_outlives_the_unit_it_was_started_in() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (server, pid, stream, test_unit) =
        start_in_unit_without_a_keeper(tmp.path(), &runtime, &[STAYS]);
    drop(stream);
    assert!(keeper_pid(tmp.path()).is_none(), "a keeper started");
    let unit = unit_of(pid);
    assert!(
        unit.starts_with("witty-server-"),
        "the server runs in {unit}"
    );
    // Logged after the server first answers.
    let logged = format!("unit=\"{unit}\"");
    poll("the server's log names its unit", || {
        server_log(tmp.path()).contains(&logged).then_some(())
    });

    test_unit.stop();

    assert!(!server.has_exited(), "the server ended");
    assert!(server.stop(LIVENESS), "the server kept running");
}

/// The program forks at once, so a program that ran before it was placed would leave its child behind.
#[test]
#[ignore = "needs a systemd user manager and cgroup v2"]
fn a_programs_children_are_in_its_terminals_scope() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    use_shell(tmp.path(), &["/bin/sh", "-c", "sleep 600 & exec /bin/sh"]);
    let (started, stream, _test_unit) = start_in_unit(tmp.path(), &runtime, &[]);
    let (window, term) = first_terminal(stream);
    let (shell_pid, _shell) = shell_of(&window, term, tmp.path(), "shell.pid");
    let (child_pid, _child) = poll("the shell's child", || {
        let pid = child_named(shell_pid, "sleep")?;
        Some((pid, Stray::open(pid, "sleep")?))
    });

    let unit = unit_of(shell_pid);
    assert!(
        unit.starts_with("witty-terminal-"),
        "the shell runs in {unit}"
    );
    assert_eq!(unit_of(child_pid), unit, "the child's unit");

    started.stop(tmp.path());
}

#[test]
#[ignore = "needs a systemd user manager and cgroup v2"]
fn a_program_that_left_the_terminal_outlives_it() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let (started, stream, _test_unit) = start_in_unit(tmp.path(), &runtime, &[]);
    let (mut window, _) = first_terminal(stream);
    // A second tab, as closing the last one could end the window.
    window.send(&ClientMsg::NewTab { cwd_from: None });
    let view = window.workspace(|w| w.tabs.len() == 2);
    let term = leaves(&view, 1)[0];
    let (shell_pid, shell) = shell_of(&window, term, tmp.path(), "shell.pid");
    let file = tmp.path().join("left.pid");
    window.type_text(
        term,
        &format!(
            "setsid sh -c 'echo $$ > \"{}\"; exec sleep 600' &\r",
            file.display()
        ),
    );
    let left_pid = pid_in(&file);
    let left = poll("the program that left", || Stray::open(left_pid, "sleep"));
    assert_eq!(unit_of(left_pid), unit_of(shell_pid), "the program's unit");

    window.send(&ClientMsg::CloseTab {
        tab: view.tabs[1].id,
    });

    assert!(shell.exits_within(LIVENESS), "the shell outlived its tab");
    assert!(
        !left.exits_within(Duration::from_secs(1)),
        "the program that left ended with its terminal"
    );
    assert!(left.kill(LIVENESS), "the program outlived SIGKILL");

    started.stop(tmp.path());
}

/// Logout stops the target a desktop's apps are part of, and with it these scopes.
#[test]
#[ignore = "needs a systemd user manager and cgroup v2"]
fn scopes_end_with_what_the_server_is_part_of() {
    require_keeper();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let target = unused_name("target");
    let part_of = format!("PartOf={target}");
    let (started, stream, test_unit) = start_in_unit(tmp.path(), &runtime, &[STAYS, &part_of]);
    let (window, term) = first_terminal(stream);
    let (shell_pid, _shell) = shell_of(&window, term, tmp.path(), "shell.pid");
    assert_eq!(property(test_unit.name(), "PartOf"), target);

    assert_scopes_are_part_of(&target, started.server_pid, shell_pid);

    started.stop(tmp.path());
}

/// A compositor that runs as a user service is bound to the session, and what it starts runs in its unit.
#[test]
#[ignore = "needs a systemd user manager and cgroup v2"]
fn scopes_end_with_what_the_server_is_bound_to() {
    require_keeper();
    require_user_manager();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let session = TestUnit::idle();
    let binds_to = format!("BindsTo={}", session.name());
    let (started, stream, test_unit) = start_in_unit(tmp.path(), &runtime, &[STAYS, &binds_to]);
    let (window, term) = first_terminal(stream);
    let (shell_pid, shell) = shell_of(&window, term, tmp.path(), "shell.pid");
    assert_eq!(property(test_unit.name(), "BindsTo"), session.name());
    assert_eq!(property(test_unit.name(), "PartOf"), "");
    assert_scopes_are_part_of(session.name(), started.server_pid, shell_pid);

    session.stop();

    assert!(started.server.exits_within(LIVENESS), "the server runs on");
    assert!(started.keeper.exits_within(LIVENESS), "the keeper runs on");
    assert!(shell.exits_within(LIVENESS), "the shell runs on");
}

/// Checks that the server and the shell `shell_pid` run in scopes that are part of `unit` alone, and bound to nothing.
fn assert_scopes_are_part_of(unit: &str, server_pid: u32, shell_pid: u32) {
    for (pid, prefix) in [
        (server_pid, "witty-server-"),
        (shell_pid, "witty-terminal-"),
    ] {
        let scope = unit_of(pid);
        assert!(scope.starts_with(prefix), "{scope} is no {prefix} scope");
        assert_eq!(property(&scope, "PartOf"), unit, "what {scope} is part of");
        assert_eq!(property(&scope, "BindsTo"), "", "what {scope} is bound to");
    }
}
