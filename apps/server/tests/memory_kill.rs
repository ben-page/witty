//! Which systemd units the server, the keeper and the terminals' programs run in, and what that does to how long they
//! live. A program the kernel kills for memory ends alone: the server, the keeper, the other terminals and the
//! program's own shell run on, though they were all started from one unit that such a kill stops whole. Stopping that
//! unit ends none of them either, and a program lives as long as it would without scopes. A window the tray opens runs
//! apart from the server too.
//!
//! On the real systemd user manager, so ignored: `scripts/check-ignored.sh systemd` runs them. Sandboxed (see
//! `support`), and `TestUnit` changes no unit but the test's own.
#![allow(clippy::expect_used)]

mod support;

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use support::keeper::*;
use support::systemd::*;
use support::{Stray, keeper_pid, require_keeper, require_tray, runtime_dir, server_command_at};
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

/// The server starts the tray helper, so a window the tray opens would run in the server's scope, and a memory kill of
/// what the window opened could end every terminal.
///
/// Nothing here reaches the user's desktop: the tray is on a bus of its own, and the programs are copies beside a
/// stand-in for the client, which a tray started from the build's folder would open for real.
#[test]
#[ignore = "needs a systemd user manager, cgroup v2, dbus-daemon and busctl"]
fn a_window_the_tray_opens_has_a_scope_of_its_own() {
    require_keeper();
    require_tray();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    let bus = PrivateBus::start(tmp.path());
    let window_file = tmp.path().join("window.pid");
    let bin = programs_with_a_stand_in_client(tmp.path(), &window_file);
    let mut command = server_command_at(&bin.join("witty-server"), tmp.path(), &runtime);
    command
        .env("WITTY_TRAY", "1")
        .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY");
    let (started, stream, _test_unit) =
        start_command_in_unit(&command, tmp.path(), &runtime, &[STAYS]);
    // The first window starts the tray.
    let (_window, _) = first_terminal(stream);
    let (tray_pid, _tray) = poll("the tray helper", || {
        let pid = child_named(started.server_pid, "witty-tray")?;
        Some((pid, Stray::open(pid, "witty-tray")?))
    });
    let server_unit = unit_of(started.server_pid);
    assert_eq!(unit_of(tray_pid), server_unit, "the tray's unit");

    bus.click_new_window(tray_pid);

    let window_pid = pid_in(&window_file);
    let window = poll("the window", || Stray::open(window_pid, "sleep"));
    let unit = unit_of(window_pid);
    assert!(
        unit.starts_with("witty-window-"),
        "the window runs in {unit}, the server in {server_unit}"
    );

    started.stop(tmp.path());
    assert!(!window.has_exited(), "the window ended with the server");
}

/// Copies of the server, the keeper and the tray helper in a folder of the sandbox `tmp`, and beside them a `witty`
/// that opens nothing: it writes its pid to `window_file` and stays.
fn programs_with_a_stand_in_client(tmp: &Path, window_file: &Path) -> PathBuf {
    let bin = tmp.join("bin");
    std::fs::create_dir(&bin).expect("bin dir");
    let built = Path::new(env!("CARGO_BIN_EXE_witty-server"));
    for name in ["witty-server", "witty-keeper", "witty-tray"] {
        std::fs::copy(built.with_file_name(name), bin.join(name)).expect("copy a program");
    }
    let client = bin.join("witty");
    let script = format!(
        "#!/bin/sh\necho $$ > '{}'\nexec sleep 600\n",
        window_file.display()
    );
    std::fs::write(&client, script).expect("the stand-in client");
    std::fs::set_permissions(&client, Permissions::from_mode(0o700)).expect("make it a program");
    bin
}

/// A `dbus-daemon` of the test's own, killed on drop. It knows no services, so it starts none for a name nobody has:
/// the user's notification service would come up on the user's desktop.
struct PrivateBus {
    daemon: Child,
    address: String,
}

impl PrivateBus {
    fn start(tmp: &Path) -> Self {
        let address = format!("unix:path={}", tmp.join("session-bus").display());
        let config = tmp.join("session-bus.conf");
        let text = format!(
            "<busconfig><type>session</type><listen>{address}</listen><auth>EXTERNAL</auth>\
             <policy context=\"default\"><allow send_destination=\"*\"/>\
             <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>"
        );
        std::fs::write(&config, text).expect("the bus's settings");
        let daemon = Command::new("dbus-daemon")
            .arg("--nofork")
            .arg(format!("--config-file={}", config.display()))
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .expect("run dbus-daemon");
        Self { daemon, address }
    }

    /// Clicks "New Window" in the menu of the tray icon that process `tray` shows, once it is there.
    fn click_new_window(&self, tray: u32) {
        /// The item's id, `NEW_WINDOW` in `witty-tray`'s `menu::ids`.
        const NEW_WINDOW: &str = "3";
        let address = format!("--address={}", self.address);
        let icon = format!("org.kde.StatusNotifierItem-{tray}-1");
        let menu = [
            &address,
            "call",
            &icon,
            "/MenuBar",
            "com.canonical.dbusmenu",
        ];
        let event = ["Event", "isvu", NEW_WINDOW, "clicked", "i", "0", "0"];
        poll("a click on the tray's menu", || {
            output_of("busctl", &[&menu[..], &event].concat()).ok()
        });
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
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
