//! The defensive git wrapper against a git dir with a newline and a `HEAD` that is not a regular file.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use common::fake::{discovery, fake_repo};
use common::{FakeClock, config, given, install_script};
use std::path::Path;
use std::time::{Duration, Instant};
use witty_context::GitProvider;
use witty_core::{Branch, ContextFact, ContextProvider, ContextRetry};

#[test]
fn a_git_dir_with_a_newline_claims_no_other_repository() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, _) = fake_repo(tmp.path(), "r", "ref: refs/heads/main\n");
    // A git dir whose name holds lines that read as another repository's
    // answer: the output has too many lines to be trusted.
    let (other, other_git) = fake_repo(tmp.path(), "other", "ref: refs/heads/evil\n");
    let dir = format!("{other_git}\n{other_git}\nfalse\ntrue\n{other}");
    let program = tmp.path().join("fake-git");
    install_script(
        &program,
        &format!("printf '%s\\n' '{dir}' '{dir}' false true '{root}'"),
    );
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    let got = p.resolve(&given(&root));
    assert!(got.is_err(), "a wrong repository was accepted: {got:?}");
}

/// Resolves `cwd` on a helper thread: a hang fails the test instead of
/// stalling it.
fn resolve_within(mut p: GitProvider, cwd: &str) -> Result<Option<ContextFact>, ContextRetry> {
    let (tx, rx) = std::sync::mpsc::channel();
    let cwd = cwd.to_owned();
    std::thread::spawn(move || {
        let _ = tx.send(p.resolve(&given(&cwd)));
    });
    rx.recv_timeout(Duration::from_secs(10))
        .expect("resolve blocked")
}

#[test]
fn a_fifo_at_head_never_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, git_dir) = fake_repo(tmp.path(), "r", "x");
    let head = format!("{git_dir}/HEAD");
    std::fs::remove_file(&head).unwrap();
    let ok = std::process::Command::new("mkfifo")
        .arg(&head)
        .status()
        .unwrap();
    assert!(ok.success());
    let program = tmp.path().join("fake-git");
    install_script(&program, &discovery(&root, &git_dir));
    let p = GitProvider::with_config(config(&program, &FakeClock::new()));
    let got = resolve_within(p, &root);
    assert!(
        matches!(got, Ok(Some(ContextFact::Git(ref g))) if g.branch == Branch::Unknown),
        "{got:?}"
    );

    // A folder at HEAD is no HEAD either.
    let (root, git_dir) = fake_repo(tmp.path(), "d", "x");
    let head = format!("{git_dir}/HEAD");
    std::fs::remove_file(&head).unwrap();
    std::fs::create_dir(&head).unwrap();
    install_script(&program, &discovery(&root, &git_dir));
    let p = GitProvider::with_config(config(&program, &FakeClock::new()));
    let got = resolve_within(p, &root);
    assert!(
        matches!(got, Ok(Some(ContextFact::Git(ref g))) if g.branch == Branch::Unknown),
        "{got:?}"
    );

    // A symlink to a regular file is followed.
    let (root, git_dir) = fake_repo(tmp.path(), "s", "x");
    let head = format!("{git_dir}/HEAD");
    let real = tmp.path().join("real-head");
    std::fs::write(&real, "ref: refs/heads/linked\n").unwrap();
    std::fs::remove_file(&head).unwrap();
    std::os::unix::fs::symlink(&real, &head).unwrap();
    install_script(&program, &discovery(&root, &git_dir));
    let p = GitProvider::with_config(config(&program, &FakeClock::new()));
    let got = resolve_within(p, &root);
    assert!(
        matches!(got, Ok(Some(ContextFact::Git(ref g))) if g.branch == Branch::Named("linked".into())),
        "{got:?}"
    );
}

/// A `HEAD` that is not a regular file is refused before it is opened: a
/// writer blocked on the FIFO stays blocked, since no reader ever attached.
#[test]
fn a_non_regular_head_is_not_opened() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, git_dir) = fake_repo(tmp.path(), "r", "x");
    let head = format!("{git_dir}/HEAD");
    std::fs::remove_file(&head).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(&head)
        .status()
        .unwrap();
    assert!(made.success());
    let writer_path = head.clone();
    let writer = std::thread::spawn(move || {
        // Blocks until some reader opens the FIFO.
        std::fs::OpenOptions::new().write(true).open(writer_path)
    });
    // Let the writer reach its open; a regression is caught either way
    // only if it did, so this is the one place a short pause is needed.
    std::thread::sleep(Duration::from_millis(100));
    let program = tmp.path().join("fake-git");
    install_script(&program, &discovery(&root, &git_dir));
    let p = GitProvider::with_config(config(&program, &FakeClock::new()));
    let _ = resolve_within(p, &root);
    // A reader that opened would release the writer within moments.
    let deadline = Instant::now() + Duration::from_millis(300);
    while !writer.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    let opened = writer.is_finished();
    // Release the writer so the test ends.
    let _reader = witty_platform::open_read_nonblocking(Path::new(&head)).unwrap();
    writer.join().unwrap().unwrap();
    assert!(!opened, "HEAD was opened although it is a FIFO");
}
