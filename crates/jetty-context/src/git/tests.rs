use std::time::Instant;

use super::*;
use crate::probe::{MAX_STUCK_PROBES, ProbeError};

/// Long enough that a missing message is a bug, not a slow machine.
const WAIT: Duration = Duration::from_secs(5);
/// The probe deadline for a test that also needs a healthy answer: a gated
/// stall times out at any deadline, and a loaded machine must not make a good
/// probe miss this one.
const HEALTHY: Duration = Duration::from_millis(250);

/// A provider whose probes give up after `HEALTHY`, whose `git` is missing (a
/// spawn would back off for `recheck`, 60 s) and whose clock stands still.
fn stuck_provider() -> GitProvider {
    let mut cfg = GitConfig::from_env();
    cfg.probe_timeout = HEALTHY;
    cfg.program = PathBuf::from("/nonexistent/jetty-test/git");
    let now = Instant::now();
    cfg.now = Arc::new(move || now);
    GitProvider::with_config(cfg)
}

fn utf8(p: &Path) -> String {
    p.to_str().expect("temp paths are UTF-8").to_owned()
}

#[test]
fn config_defaults_match_the_constants() {
    let cfg = GitConfig::from_env();
    assert_eq!(cfg.program, PathBuf::from("git"));
    assert_eq!(cfg.timeout, Duration::from_secs(2));
    assert_eq!(cfg.backoff_start, Duration::from_secs(5));
    assert_eq!(cfg.backoff_max, Duration::from_secs(300));
    assert_eq!(cfg.recheck, Duration::from_secs(60));
    assert_eq!(cfg.probe_timeout, Duration::from_secs(1));
    assert_eq!(PROBE_TIMEOUT, Duration::from_secs(1));
    assert_eq!(MAX_STUCK_PROBES, 16);
    assert_eq!(MAX_GIT_OUTPUT, 65_536);
    assert_eq!(MAX_HEAD_BYTES, 4096);
    assert_eq!(MAX_GIT_CHILDREN, 1);
    assert_eq!(MAX_DISCOVERIES, 256);
    assert_eq!(GitProvider::new().id(), "git");
}

#[test]
fn one_word_takes_a_single_clean_line() {
    assert_eq!(one_word("topic\n"), Some("topic"));
    assert_eq!(one_word("feat/x"), Some("feat/x"));
    assert_eq!(one_word(""), None);
    assert_eq!(one_word("\n"), None);
    assert_eq!(one_word("a\nb\n"), None);
    assert_eq!(one_word("a b\n"), None);
    assert!(is_short_id("abc1234"));
    assert!(!is_short_id("abc"));
    assert!(!is_short_id("xyz1234"));
}

#[test]
fn a_stuck_folder_probe_is_unknown_and_backs_off() {
    let dir = tempfile::tempdir().expect("tempdir");
    let d = utf8(dir.path());
    let mut p = stuck_provider();
    let gate = p.stall_probes_under(&d);
    assert_eq!(
        p.resolve(&d),
        Err(ContextRetry {
            after: BACKOFF_START
        }),
        "a stuck folder is unknown for the back-off; 60 s would mean git was spawned"
    );
    assert_eq!(p.stuck_probes(), 1);
    assert!(p.resolve(&d).is_err(), "a folder still stuck stays unknown");
    assert_eq!(
        p.stuck_probes(),
        1,
        "a stuck folder is refused, not probed again"
    );
    drop(gate);
    assert!(p.settle_probes(WAIT));
}

/// A folder and a git dir whose `HEAD` names `main`: the temp dirs (kept
/// alive by the caller) and their paths.
fn cached_folder_dirs() -> (tempfile::TempDir, tempfile::TempDir, String, String) {
    let cwd = tempfile::tempdir().expect("tempdir");
    let git = tempfile::tempdir().expect("tempdir");
    std::fs::write(git.path().join("HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    let (d, git_dir) = (utf8(cwd.path()), utf8(git.path()));
    (cwd, git, d, git_dir)
}

/// Seeds `p`'s cache with folder `d` in the repo whose git dir is `git_dir`
/// and whose common dir is `<git_dir>/common`.
fn seed_cache(p: &mut GitProvider, d: &str, git_dir: &str) {
    p.discoveries.insert(
        d.to_owned(),
        Cached {
            discovery: Discovery {
                git_dir: git_dir.to_owned(),
                common_dir: format!("{git_dir}/common"),
                worktree: Some(d.to_owned()),
            },
            walk_from: None,
        },
    );
}

#[test]
fn a_stuck_head_read_keeps_a_cached_folder_unknown() {
    let (_cwd, _git, d, git_dir) = cached_folder_dirs();
    let common_dir = format!("{git_dir}/common");
    let mut p = stuck_provider();
    seed_cache(&mut p, &d, &git_dir);
    let gate = p.stall_probes_under(&git_dir);
    assert_eq!(
        p.resolve(&d),
        Err(ContextRetry {
            after: BACKOFF_START
        }),
        "a stuck HEAD read is unknown: not `Ok(None)`, not a git run"
    );
    assert_eq!(
        p.runner.retry_after(&common_dir),
        BACKOFF_START,
        "backs off on the common dir"
    );
    assert_eq!(p.runner.retry_after(&d), Duration::ZERO);
    assert!(p.discoveries.contains_key(&d), "the discovery stays cached");
    drop(gate);
    assert!(
        p.settle_probes(WAIT),
        "the stuck read ends once its gate opens"
    );
    match p.resolve(&d) {
        Ok(Some(ContextFact::Git(g))) => assert_eq!(g.branch, Branch::Named("main".to_owned())),
        other => panic!("expected the cached folder's context, got {other:?}"),
    }
}

#[test]
fn a_cache_hit_that_needs_no_git_resets_its_folders_back_off() {
    let (_cwd, _git, d, git_dir) = cached_folder_dirs();
    let mut p = stuck_provider();
    seed_cache(&mut p, &d, &git_dir);
    let stalled = |p: &mut GitProvider| {
        let gate = p.stall_probes_under(&git_dir);
        let r = p.resolve(&d);
        drop(gate);
        assert!(
            p.settle_probes(WAIT),
            "the stuck read ends once its gate opens"
        );
        r
    };
    let first = Err(ContextRetry {
        after: BACKOFF_START,
    });
    assert_eq!(stalled(&mut p), first);
    assert!(
        matches!(p.resolve(&d), Ok(Some(_))),
        "the cache answers once the read returns"
    );
    assert_eq!(
        stalled(&mut p),
        first,
        "a stall after a good answer starts the back-off again, not doubled"
    );
}

/// Fills `p`'s prober to the cap with stuck probes on other paths, one gate
/// each, then gives healthy probes room (`HEALTHY`). The stalls use a 5 ms
/// deadline so that sixteen of them stay fast.
fn fill_the_prober(p: &mut GitProvider) -> Vec<crossbeam_channel::Sender<()>> {
    p.prober.set_timeout(Duration::from_millis(5));
    let gates = (0..MAX_STUCK_PROBES)
        .map(|i| {
            let path = format!("/stuck/{i}");
            let gate = p.stall_probes_under(&path);
            assert!(
                matches!(p.prober.run(&path, || ()), Err(ProbeError::TimedOut(_))),
                "{path} did not time out"
            );
            gate
        })
        .collect();
    assert_eq!(p.stuck_probes(), MAX_STUCK_PROBES);
    p.prober.set_timeout(HEALTHY);
    gates
}

#[test]
fn a_full_prober_does_not_grow_a_healthy_folders_back_off() {
    let (_cwd, _git, d, git_dir) = cached_folder_dirs();
    let common_dir = format!("{git_dir}/common");
    let mut p = stuck_provider();
    seed_cache(&mut p, &d, &git_dir);
    let mut gates = fill_the_prober(&mut p);
    let retry = Err(ContextRetry {
        after: BACKOFF_START,
    });
    assert_eq!(p.resolve(&d), retry, "refused: the prober is full");
    assert_eq!(
        p.resolve(&d),
        retry,
        "a second refusal asks at the start value, not at double"
    );
    assert_eq!(
        p.runner.retry_after(&common_dir),
        Duration::ZERO,
        "a full prober says nothing about the folder: no back-off"
    );
    drop(gates.pop());
    let deadline = Instant::now() + WAIT;
    while p.stuck_probes() >= MAX_STUCK_PROBES && Instant::now() < deadline {
        p.settle_probes(Duration::from_millis(10));
    }
    match p.resolve(&d) {
        Ok(Some(ContextFact::Git(g))) => assert_eq!(g.branch, Branch::Named("main".to_owned())),
        other => panic!("expected the folder's context below the cap, got {other:?}"),
    }
    drop(gates);
}
