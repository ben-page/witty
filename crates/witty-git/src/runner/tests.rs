//! A stalled Git, a helper with a held pipe, a flood and a missing executable.

use super::*;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;

fn fake(program: &str, limit: usize, timeout: Duration) -> Result<Output, Failure> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("git");
    fs::write(&path, format!("#!/bin/sh\n{program}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    let git = Git::new([
        ("PATH".into(), dir.path().into()),
        ("GIT_DIR".into(), "bad".into()),
        ("GIT_CONFIG_COUNT".into(), "100".into()),
    ]);
    let run = Run {
        git: &git,
        folder: "/tmp",
        deadline: Instant::now() + timeout,
        cancelled: &|| false,
    };
    run.run(&["status"], limit)
}

#[test]
fn silent_process_and_held_pipe_time_out() {
    for program in [
        "/bin/sleep 60",
        "/bin/sleep 60 & exit 0",
        "exec 1>&-; /bin/sleep 60",
    ] {
        assert!(matches!(
            fake(program, 4096, Duration::from_millis(150)),
            Err(Failure::Timeout)
        ));
    }
}

#[test]
fn cap_and_environment_are_enforced_before_returning() {
    let flood = fake("while :; do echo abcdef; done", 81, Duration::from_secs(3)).unwrap();
    assert!(flood.cut);
    assert_eq!(flood.bytes.len(), 81);
    let probe = fake(
        r#"echo "$GIT_DIR/$GIT_CONFIG_COUNT/$GIT_TERMINAL_PROMPT""#,
        32,
        Duration::from_secs(3),
    )
    .unwrap();
    assert_eq!(probe.bytes, b"//0\n");
    assert!(!probe.cut);
}

#[test]
fn a_relative_search_path_does_not_turn_into_a_search_of_the_current_directory() {
    for raw in [".:relative:", "", ":./bin::/usr/bin"] {
        let env = environment([("PATH".into(), raw.into())]);
        let path = &env.iter().find(|(k, _)| k == "PATH").unwrap().1;
        assert!(!path.is_empty());
        assert!(std::env::split_paths(path).all(|p| p.is_absolute()));
    }
}
