//! Flooded pipes, quiet cancellation and untrusted messages.
#![allow(clippy::unwrap_used)]
use super::*;
use crate::Git;
use std::os::unix::fs::PermissionsExt;
use std::time::Instant;

fn with_child(script: &str, f: impl FnOnce(&Run<'_>)) {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("git");
    std::fs::write(&exe, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
    let git = Git::new([("PATH".into(), dir.path().into())]);
    let read = Run {
        git: &git,
        folder: dir.path().to_str().unwrap(),
        deadline: Instant::now() + Duration::from_secs(4),
        cancelled: &|| false,
    };
    f(&read);
}

#[test]
fn full_duplex_output_is_drained_at_the_cap_even_if_stdin_blocks() {
    with_child(
        "/usr/bin/head -c 300000 /dev/zero >&2; /usr/bin/head -c 300000 /dev/zero; /bin/cat >/dev/null; exit 5",
        |r| {
            let result = run(r, &(), &[], &vec![7; 512 * 1024], &[], &[5], false).unwrap();
            assert_eq!(result.code, 5);
            assert_eq!(
                (result.stdout.len(), result.stderr.len()),
                (131_072, 131_072)
            );
            assert!(result.cut);
        },
    );
}

#[test]
fn interrupted_commands_are_uncertain_and_never_retried() {
    with_child("/bin/sleep 20 & wait", |r| {
        let start = Instant::now();
        let r = Run {
            cancelled: &|| start.elapsed() >= Duration::from_millis(100),
            ..*r
        };
        let problem = run(&r, &(), &[], &[], &[], &[0], false).err().unwrap();
        assert!(problem.uncertain);
        assert!(start.elapsed() < Duration::from_secs(2));
    });
}

#[test]
fn raw_urls_secrets_and_input_stay_out_of_failures() {
    with_child(
        "echo 'remote: https://someone:secret@site/path' >&2; echo 'password=hidden' >&2; /bin/cat >&2; exit 1",
        |r| {
            let problem = run(r, &(), &[], b"private text\n", &[], &[0], false)
                .err()
                .unwrap();
            for secret in ["secret", "https", "hidden", "private", "someone"] {
                assert!(!problem.message.contains(secret));
            }
        },
    );
}

/// A clone or a new repository is the first that Git is asked there.
#[test]
fn a_git_that_is_too_old_is_named_with_the_version_it_needs() {
    with_child(
        "[ \"$1\" = version ] && { echo 'git version 2.43.0'; exit 0; }; echo 'unknown option' >&2; exit 129",
        |r| {
            let problem = run(r, &(), &[], &[], &[], &[0], true).err().unwrap();
            assert_eq!(
                problem.message,
                "Git tabs need Git 2.45 or newer, and the server found Git 2.43."
            );
            assert!(!problem.uncertain);
        },
    );
}
