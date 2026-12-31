//! A program the kernel kills for memory ends alone: the server, the keeper, the other terminals and the program's own
//! shell run on, though they were all started from one systemd unit that such a kill stops whole.
//!
//! On the real systemd user manager, so ignored: `scripts/check-ignored.sh systemd` runs it. Sandboxed (see
//! `support`), and `TestUnit` changes no unit but the test's own.
#![allow(clippy::expect_used)]

mod support;

use support::keeper::*;
use support::systemd::*;
use support::{require_keeper, runtime_dir};
use witty_protocol::ClientMsg;

#[test]
#[ignore = "needs a systemd user manager with the memory controller that counts memory kills (systemd 259)"]
fn a_memory_kill_in_one_terminal_leaves_the_server_and_the_others_running() {
    require_keeper();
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
