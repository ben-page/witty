//! The defensive git wrapper when git hangs, crashes, prints garbage, is not there, or fails once.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use common::fake::{fake_repo, unknown};
use common::{FakeClock, canon, config, given, install_script, line_count};
use jetty_context::{GitProvider, HostConfig, HostSpawner};
use jetty_core::{
    Branch, ContextAnswer, ContextFact, ContextKey, ContextProvider, ContextSink, ContextSpawner,
    TerminalId,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[test]
fn hung_git_is_killed_and_reaped() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, _) = fake_repo(tmp.path(), "r", "ref: refs/heads/main\n");
    let pid_file = tmp.path().join("pid");
    let program = tmp.path().join("fake-git");
    install_script(
        &program,
        &format!("echo $$ > '{}'\nexec sleep 30", pid_file.display()),
    );
    // The fake writes its pid before it hangs. A 1 s timeout leaves a loaded
    // machine ample time for `sh` to start and write it (writing it takes
    // milliseconds), and the hang itself is 30 s, far past every bound here.
    let timeout = Duration::from_secs(1);
    let mut cfg = config(&program, &FakeClock::new());
    cfg.timeout = timeout;
    let mut p = GitProvider::with_config(cfg);
    let start = Instant::now();
    assert_eq!(p.resolve(&given(&root)), unknown(5_000));
    let took = start.elapsed();
    assert!(took >= timeout, "returned before the timeout: {took:?}");
    assert!(took < timeout + Duration::from_secs(1), "{took:?}");
    let pid = std::fs::read_to_string(&pid_file)
        .expect("the fake did not write its pid within the 1 s timeout");
    assert!(!pid.trim().is_empty(), "empty pid file");
    let proc_dir = PathBuf::from(format!("/proc/{}", pid.trim()));
    // A child that takes over 100 ms to die is reaped on a reaper thread, so
    // the reap may finish after `resolve` returns.
    let deadline = Instant::now() + Duration::from_secs(5);
    while proc_dir.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!proc_dir.exists(), "{} still exists", proc_dir.display());
}

/// A fake that reads the word in `mode`, counts its run, then acts on the
/// word: `ok` prints a discovery whose git and common dir are the folder
/// itself and whose `HEAD` is missing (so every resolve discovers again);
/// anything else runs `fail`. `mode` is read before the count grows, so a run
/// already counted acts on the word it read then, never on one written after.
fn moody_git(tmp: &Path, folder: &str, fail: &str) -> (PathBuf, PathBuf, PathBuf) {
    let count = tmp.join("count");
    let mode = tmp.join("mode");
    let program = tmp.join("fake-git");
    install_script(
        &program,
        &format!(
            "m=\"$(cat '{mode}' 2>/dev/null)\"\n\
             echo x >> '{count}'\n\
             case \"$m\" in\n\
             ok) printf '%s\\n' '{folder}' '{folder}' false false ;;\n\
             *) {fail} ;;\n\
             esac",
            count = count.display(),
            mode = mode.display(),
        ),
    );
    (program, count, mode)
}

#[test]
fn crashing_git_gives_no_context_and_backs_off() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("f");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = canon(&folder);
    let (program, count, mode) = moody_git(tmp.path(), &folder, "kill -SEGV $$");
    let clock = FakeClock::new();
    let mut p = GitProvider::with_config(config(&program, &clock));
    let at = |ms: u64, p: &mut GitProvider| {
        clock.set_ms(ms);
        p.resolve(&given(&folder))
    };

    assert_eq!(at(0, &mut p), unknown(5_000));
    assert_eq!(line_count(&count), 1);
    assert_eq!(at(4_999, &mut p), unknown(1));
    assert_eq!(line_count(&count), 1);
    assert_eq!(at(5_000, &mut p), unknown(10_000));
    assert_eq!(line_count(&count), 2);
    assert_eq!(at(5_000, &mut p), unknown(10_000));
    assert_eq!(at(14_999, &mut p), unknown(1));
    assert_eq!(line_count(&count), 2);

    // A success resets the back-off: the next failure waits 5 s again, not 20 s.
    std::fs::write(&mode, "ok").unwrap();
    let fact = at(15_000, &mut p)
        .expect("a working git answers")
        .expect("a working git gives context");
    let ContextFact::Git(g) = fact else {
        panic!("{fact:?}")
    };
    assert_eq!(g.branch, Branch::Unknown);
    assert_eq!(line_count(&count), 3);
    std::fs::write(&mode, "crash").unwrap();
    assert_eq!(at(15_000, &mut p), unknown(5_000));
    assert_eq!(line_count(&count), 4);
    assert_eq!(at(19_999, &mut p), unknown(1));
    assert_eq!(line_count(&count), 4);
    assert_eq!(at(20_000, &mut p), unknown(10_000));
    assert_eq!(line_count(&count), 5);
}

#[test]
fn garbage_output_gives_no_context_and_backs_off() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("f");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = canon(&folder);
    let (program, count, mode) = moody_git(
        tmp.path(),
        &folder,
        "if [ \"$(cat \"$0.mode\" 2>/dev/null)\" = two ]; then printf '/a\\n/b\\n'; \
         else head -c 256 /dev/urandom; fi",
    );
    let two = PathBuf::from(format!("{}.mode", program.display()));
    std::fs::write(&mode, "garbage").unwrap();
    let clock = FakeClock::new();
    let mut p = GitProvider::with_config(config(&program, &clock));
    let at = |ms: u64, p: &mut GitProvider| {
        clock.set_ms(ms);
        p.resolve(&given(&folder))
    };

    assert_eq!(at(0, &mut p), unknown(5_000));
    assert_eq!(line_count(&count), 1);
    assert_eq!(at(4_999, &mut p), unknown(1));
    assert_eq!(line_count(&count), 1);
    std::fs::write(&two, "two").unwrap();
    assert_eq!(at(5_000, &mut p), unknown(10_000));
    assert_eq!(line_count(&count), 2);
    assert_eq!(at(14_999, &mut p), unknown(1));
    assert_eq!(line_count(&count), 2);
    assert_eq!(at(15_000, &mut p), unknown(20_000));
    assert_eq!(line_count(&count), 3);
}

// `missing_git_gives_no_context_and_is_rechecked_later` is in
// `tests/missing_git.rs`: it captures `tracing` output, and its `info`
// callsite must not be hit concurrently by another test in the same process
// (tracing caches callsite interest process-wide).

#[test]
fn unexecutable_git_is_treated_as_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, _) = fake_repo(tmp.path(), "r", "ref: refs/heads/main\n");
    let program = tmp.path().join("fake-git");
    std::fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
    let count = tmp.path().join("count");
    let clock = FakeClock::new();
    let mut p = GitProvider::with_config(config(&program, &clock));
    assert_eq!(p.resolve(&given(&root)), unknown(60_000));
    install_script(
        &program,
        &format!("echo x >> '{}'\nexit 128", count.display()),
    );
    clock.set_ms(59_999);
    assert_eq!(p.resolve(&given(&root)), unknown(1));
    assert_eq!(line_count(&count), 0);
    clock.set_ms(60_000);
    assert_eq!(p.resolve(&given(&root)), Ok(None));
    assert_eq!(line_count(&count), 1);
}

#[test]
fn not_a_repo_is_not_a_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, _) = fake_repo(tmp.path(), "r", "ref: refs/heads/main\n");
    let count = tmp.path().join("count");
    let program = tmp.path().join("fake-git");
    install_script(
        &program,
        &format!("echo x >> '{}'\nexit 128", count.display()),
    );
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    assert_eq!(p.resolve(&given(&root)), Ok(None));
    assert_eq!(p.resolve(&given(&root)), Ok(None));
    assert_eq!(line_count(&count), 2);
}

/// Sends every answer it is given to a channel.
struct ChannelSink(crossbeam_channel::Sender<ContextAnswer>);

impl ContextSink for ChannelSink {
    fn context(&self, answer: ContextAnswer) {
        let _ = self.0.send(answer);
    }
}

#[test]
fn git_that_fails_once_sends_one_context() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("proj");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = canon(&folder);
    let (program, count, mode) = moody_git(tmp.path(), &folder, "kill -SEGV $$");
    let mut cfg = config(&program, &FakeClock::new());
    cfg.now = std::sync::Arc::new(Instant::now);
    cfg.backoff_start = Duration::from_millis(30);
    let host_cfg = HostConfig::new(Duration::from_millis(50), Duration::from_millis(50));
    let spawner = HostSpawner::new(vec![Box::new(GitProvider::with_config(cfg))], host_cfg);
    let (tx, rx) = crossbeam_channel::unbounded();
    let host = Box::new(spawner).start(std::sync::Arc::new(ChannelSink(tx)));

    let key = ContextKey::Terminal(TerminalId::from(1));
    host.locate(key, given(&folder));
    // The first run fails; once it has, the git works.
    let deadline = Instant::now() + Duration::from_secs(5);
    while line_count(&count) == 0 {
        assert!(Instant::now() < deadline, "git was never run");
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::write(&mode, "ok").unwrap();

    let got = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("a context after the retry");
    assert_eq!((got.key, got.folder), (key, given(&folder)));
    let g = got.ctx.git.as_ref().expect("the repository");
    assert_eq!(g.repo.as_str(), folder);
    // Nothing else follows: the failed lookup sent no empty context first and the retry adds no second one.
    assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
    // The context came from a retry, after a failed first run.
    assert!(line_count(&count) >= 2, "{} runs", line_count(&count));
}
