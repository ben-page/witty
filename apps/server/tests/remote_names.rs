//! What a tab is called while `ssh` runs in it, end to end: a real server and shell with a protocol client as the
//! window, and a script called `ssh` in the real one's place. It connects to nothing: each line typed to it becomes
//! the title, as a remote shell sets one, until `exit`.
//!
//! Sandboxed as the upgrade tests are (see `support`).
#![allow(clippy::expect_used)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use support::upgrade::window::Window;
use support::upgrade::{LIVENESS, logs, old_server_with, server_at, upgrade, wait_file};
use support::{keeper_log, require_client, require_keeper, runtime_dir};
use witty_protocol::ServerMsg;

/// The script that stands in for ssh. The test sees the host's name before it types a title: Witty takes a title that
/// comes before it has seen ssh for the shell's own.
const SSH: &str = r#"#!/bin/sh
while read -r line && [ "$line" != exit ]; do
    printf '\033]2;%s\007' "$line"
done
"#;

/// Puts [`SSH`] in a folder of its own in the sandbox `tmp`, and returns the folder.
fn stand_in(tmp: &Path) -> String {
    let bin = tmp.join("bin");
    std::fs::create_dir(&bin).expect("the stand-in's folder");
    let ssh = bin.join("ssh");
    std::fs::write(&ssh, SSH).expect("write the stand-in");
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o700))
        .expect("make it executable");
    bin.to_str().expect("UTF-8").to_owned()
}

/// Runs `ssh build-box` in a shell in the folder `app`, once that shell says that its `ssh` is the stand-in.
fn connect(window: &Window, tmp: &Path) {
    std::fs::create_dir(tmp.join("app")).expect("the shell's folder");
    window.type_line("cd app");
    wait_title(window, "app");
    let found = tmp.join("which-ssh");
    window.type_line(&format!("command -v ssh > '{}'", found.display()));
    let ssh = tmp.join("bin").join("ssh");
    wait_file(
        &found,
        &format!("{}\n", ssh.display()),
        "the shell's ssh",
        tmp,
    );
    window.type_line("ssh build-box");
    wait_title(window, "build-box");
}

/// Waits until the first tab is called `title`.
fn wait_title(window: &Window, title: &str) {
    window.wait_workspace(&format!("a tab called {title:?}"), |w| {
        w.tabs.first().is_some_and(|tab| tab.title == *title)
    });
}

/// The tab says the host, then the host and the title set there, and is named after its folder again when ssh ends.
/// An upgrade while ssh runs finds the host again.
#[test]
fn a_tab_is_named_after_the_host_while_ssh_runs() {
    require_keeper();
    require_client();
    let tmp = tempfile::tempdir().expect("tempdir");
    let runtime = runtime_dir(tmp.path(), "run");
    // The stand-in's folder alone: without it the shell finds no ssh at all, never the real one.
    let path = stand_in(tmp.path());
    let (mut sandbox, old_pid, old, window) =
        old_server_with(tmp.path(), &runtime, &[("PATH", &path)]);
    let keeper = sandbox.keeper();
    connect(&window, tmp.path());
    window.type_line("htop");
    wait_title(&window, "build-box \u{b7} htop");
    window.type_line("exit");
    wait_title(&window, "app");

    window.type_line("ssh build-box");
    wait_title(&window, "build-box");
    upgrade(tmp.path(), &runtime, 1);
    window.wait("Relaunch", |m| matches!(m, ServerMsg::Relaunch { .. }));
    assert!(
        old.exits_within(LIVENESS),
        "the old server kept running; {}",
        logs(tmp.path())
    );
    let (_new_pid, new) = server_at(&runtime, Some(old_pid));
    let window = Window::return_to(&runtime, &window);
    wait_title(&window, "build-box");
    window.type_line("make");
    wait_title(&window, "build-box \u{b7} make");
    window.type_line("exit");
    wait_title(&window, "app");
    assert!(new.stop(LIVENESS), "the new server kept running");
    assert!(keeper.exits_within(LIVENESS), "{}", keeper_log(tmp.path()));
}
