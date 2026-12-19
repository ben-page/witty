//! A real launch from a process with a controlled server environment (ADR-0030).
#![allow(clippy::expect_used)]

mod common;

use std::process::Command;
use std::time::Duration;

#[test]
fn real_spawn_filters_the_environment_and_chooses_a_home() {
    const CHILD_HOME: &str = "WITTY_TEST_CHILD_HOME";
    // Run the PTY in a subprocess so no other test sees the server's variables.
    if let Some(home) = std::env::var_os(CHILD_HOME) {
        let home = home.into_string().expect("UTF-8 temporary folder");
        assert_eq!(std::env::var("TMUX").as_deref(), Ok("outer"));
        let check = r#"
            test -t 0 || exit 11
            test -z "${TMUX+x}" || exit 12
            test "$HOME" = "$WITTY_TEST_CHILD_HOME" || exit 13
            test . -ef "$WITTY_TEST_START_IN" || exit 14
        "#;
        let mut spec = common::spec_sized(&["/bin/sh", "-c", check], 80, 24);
        spec.env.push(("HOME".into(), home));
        let shell = common::start_spec(spec);
        assert_eq!(
            shell.exited.recv_timeout(Duration::from_secs(10)),
            Ok(Some(0)),
            "11 needs a PTY, 12 leaked TMUX, 13 wrong HOME, 14 wrong folder"
        );
        return;
    }

    let root = tempfile::tempdir().expect("private root");
    let child = root.path().join("child");
    let file = root.path().join("file");
    let missing = root.path().join("missing");
    std::fs::create_dir(&child).expect("child home");
    std::fs::write(&file, []).expect("regular file");
    for (server, expected) in [
        (root.path(), root.path()),
        (&file, &child),
        (&missing, &child),
    ] {
        let output = Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "real_spawn_filters_the_environment_and_chooses_a_home",
            ])
            .env_clear()
            .env("SHELL", "/bin/sh")
            .env("HOME", server)
            .env("TMUX", "outer")
            .env(CHILD_HOME, &child)
            .env("WITTY_TEST_START_IN", expected)
            .output()
            .expect("run isolated spawn test");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "server home {}\n{stdout}\n{}",
            server.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
