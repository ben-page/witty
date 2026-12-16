use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use jetty_platform::{ProcessHandle, Signal};

use super::reap::MAX_UNREAPED;
use super::*;
use crate::test_support::given;
use jetty_platform::probe::{COOL_DOWN_START, MAX_STUCK_PROBES, ProbeError};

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
fn the_providers_probe_thread_is_named_for_the_context_host() {
    let mut p = stuck_provider();
    let name = p
        .prober
        .run("/a", || std::thread::current().name().map(str::to_owned));
    assert_eq!(
        name.expect("name probe").as_deref(),
        Some("jetty-ctx-probe")
    );
}

#[test]
fn a_stuck_folder_probe_is_unknown_and_backs_off() {
    let dir = tempfile::tempdir().expect("tempdir");
    let d = utf8(dir.path());
    let mut p = stuck_provider();
    let gate = p.stall_probes_under(&d);
    assert_eq!(
        p.resolve(&given(&d)),
        Err(ContextRetry {
            after: BACKOFF_START
        }),
        "a stuck folder is unknown for the back-off; 60 s would mean git was spawned"
    );
    assert_eq!(p.stuck_probes(), 1);
    assert!(
        p.resolve(&given(&d)).is_err(),
        "a folder still stuck stays unknown"
    );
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
            entries: None,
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
        p.resolve(&given(&d)),
        Err(ContextRetry {
            after: BACKOFF_START
        }),
        "a stuck HEAD read is unknown: not `Ok(None)`, not a git run"
    );
    assert_eq!(
        p.runner.retry_after(&d),
        BACKOFF_START,
        "backs off on the folder: the failure is its own evidence"
    );
    assert_eq!(
        p.runner.retry_after(&common_dir),
        Duration::ZERO,
        "not on the common dir: the repo's other folders keep running git"
    );
    assert!(p.discoveries.contains_key(&d), "the discovery stays cached");
    drop(gate);
    assert!(
        p.settle_probes(WAIT),
        "the stuck read ends once its gate opens"
    );
    p.prober.advance_clock(COOL_DOWN_START);
    match p.resolve(&given(&d)) {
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
        let r = p.resolve(&given(&d));
        drop(gate);
        assert!(
            p.settle_probes(WAIT),
            "the stuck read ends once its gate opens"
        );
        p.prober.advance_clock(COOL_DOWN_START);
        r
    };
    let first = Err(ContextRetry {
        after: BACKOFF_START,
    });
    assert_eq!(stalled(&mut p), first);
    assert!(
        matches!(p.resolve(&given(&d)), Ok(Some(_))),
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
    let mut p = stuck_provider();
    seed_cache(&mut p, &d, &git_dir);
    let mut gates = fill_the_prober(&mut p);
    let retry = Err(ContextRetry {
        after: BACKOFF_START,
    });
    assert_eq!(p.resolve(&given(&d)), retry, "refused: the prober is full");
    assert_eq!(
        p.resolve(&given(&d)),
        retry,
        "a second refusal asks at the start value, not at double"
    );
    assert_eq!(
        p.runner.retry_after(&d),
        Duration::ZERO,
        "a full prober says nothing about the folder: no back-off on the folder, its key"
    );
    drop(gates.pop());
    let deadline = Instant::now() + WAIT;
    while p.stuck_probes() >= MAX_STUCK_PROBES && Instant::now() < deadline {
        p.settle_probes(Duration::from_millis(10));
    }
    match p.resolve(&given(&d)) {
        Ok(Some(ContextFact::Git(g))) => assert_eq!(g.branch, Branch::Named("main".to_owned())),
        other => panic!("expected the folder's context below the cap, got {other:?}"),
    }
    drop(gates);
}

/// A fake `git` in its own temp dir, a repo-like folder it discovers, and the
/// marker it writes when it runs.
struct FakeGit {
    _bin: tempfile::TempDir,
    _repo: tempfile::TempDir,
    program: String,
    folder: String,
    marker: PathBuf,
}

/// Installs a fake `git` that writes a marker and prints the discovery of a
/// repo-like folder whose `HEAD` names `main`. Run once with `--probe` until
/// the kernel no longer reports it busy (another test thread that forked while
/// the file was open for writing holds it until its child execs).
fn fake_git() -> FakeGit {
    let bin = tempfile::tempdir().expect("tempdir");
    let repo = tempfile::tempdir().expect("tempdir");
    let folder = utf8(&std::fs::canonicalize(repo.path()).expect("canonical"));
    let git_dir = format!("{folder}/.git");
    std::fs::create_dir(&git_dir).expect("mkdir .git");
    std::fs::write(format!("{git_dir}/HEAD"), "ref: refs/heads/main\n").expect("write HEAD");
    let marker = bin.path().join("ran");
    let program = bin.path().join("git");
    let text = format!(
        "#!/bin/sh\n[ \"$1\" = --probe ] && exit 0\necho run >> '{}'\nprintf '%s\\n' '{git_dir}' '{git_dir}' false true '{folder}'\n",
        marker.display()
    );
    std::fs::write(&program, text).expect("write fake git");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let deadline = Instant::now() + WAIT;
    loop {
        match Command::new(&program).arg("--probe").status() {
            Ok(s) => {
                assert!(s.success());
                break;
            }
            Err(e) if e.kind() == ErrorKind::ExecutableFileBusy && Instant::now() < deadline => {
                std::thread::yield_now();
            }
            Err(e) => panic!("probe {}: {e}", program.display()),
        }
    }
    FakeGit {
        program: utf8(&program),
        _bin: bin,
        _repo: repo,
        folder,
        marker,
    }
}

/// A provider running `git`'s fake, whose probes give up after `HEALTHY`, on a
/// clock the test moves (milliseconds past the start).
fn fake_provider(git: &FakeGit) -> (GitProvider, Arc<AtomicU64>) {
    let mut cfg = GitConfig::from_env();
    cfg.probe_timeout = HEALTHY;
    cfg.program = PathBuf::from(&git.program);
    let offset = Arc::new(AtomicU64::new(0));
    let (base, ms) = (Instant::now(), Arc::clone(&offset));
    cfg.now = Arc::new(move || base + Duration::from_millis(ms.load(Ordering::SeqCst)));
    (GitProvider::with_config(cfg), offset)
}

#[test]
fn a_stuck_spawn_is_unknown_and_holds_spawning() {
    let git = fake_git();
    let (mut p, clock) = fake_provider(&git);
    let gate = p.stall_probes_under(&git.program);
    assert_eq!(
        p.resolve(&given(&git.folder)),
        Err(ContextRetry {
            after: BACKOFF_START
        }),
        "a spawn that does not return is unknown for the hold"
    );
    assert_eq!(p.stuck_probes(), 1, "the spawn is the stuck probe");
    assert!(!git.marker.exists(), "git ran past the stalled spawn");
    assert!(p.resolve(&given(&git.folder)).is_err(), "spawning is held");
    assert_eq!(p.stuck_probes(), 1, "a held spawn is not tried again");
    drop(gate);
    assert!(
        p.settle_probes(WAIT),
        "the stuck spawn ends once its gate opens"
    );
    clock.store(
        u64::try_from(BACKOFF_START.as_millis()).expect("ms") + 1,
        Ordering::SeqCst,
    );
    match p.resolve(&given(&git.folder)) {
        Ok(Some(ContextFact::Git(g))) => assert_eq!(g.branch, Branch::Named("main".to_owned())),
        other => panic!("expected the folder's context after the hold, got {other:?}"),
    }
}

#[test]
fn at_the_reaper_cap_git_is_not_started() {
    let git = fake_git();
    let (mut p, _clock) = fake_provider(&git);
    let handles: Vec<ProcessHandle> = (0..MAX_UNREAPED)
        .map(|_| {
            let child = Command::new("sleep")
                .arg("30")
                .spawn()
                .expect("spawn sleep");
            let pidfd = ProcessHandle::open(child.id()).expect("pidfd");
            p.runner.reaper().reap(child, None, Duration::ZERO);
            pidfd
        })
        .collect();
    let r = p.resolve(&given(&git.folder));
    for h in &handles {
        h.send_signal(Signal::Kill).expect("kill sleep");
    }
    assert!(
        p.runner.reaper().settle(WAIT),
        "the reaper threads end once their children die"
    );
    match r {
        Err(ContextRetry { after }) => assert!(after >= BACKOFF_START, "{after:?}"),
        other => panic!("expected unknown at the reaper cap, got {other:?}"),
    }
    assert!(!git.marker.exists(), "git ran at the reaper cap");
}

#[test]
fn an_untrusted_walk_misses_without_reading_head() {
    let git = fake_git();
    let (mut p, _clock) = fake_provider(&git);
    let (_cwd, _old, _, old_git_dir) = cached_folder_dirs();
    p.discoveries.insert(
        git.folder.clone(),
        Cached {
            discovery: Discovery {
                git_dir: old_git_dir.clone(),
                common_dir: old_git_dir.clone(),
                worktree: Some("/".to_owned()),
            },
            walk_from: Some(git.folder.clone()),
            entries: None,
        },
    );
    let gate = p.stall_probes_under(&old_git_dir);
    let r = p.resolve(&given(&git.folder));
    drop(gate);
    assert_eq!(
        p.stuck_probes(),
        0,
        "the cached HEAD was read though the walk would miss"
    );
    match r {
        Ok(Some(ContextFact::Git(g))) => assert_eq!(g.branch, Branch::Named("main".to_owned())),
        other => panic!("expected the folder discovered again, got {other:?}"),
    }
    assert!(git.marker.exists(), "git ran");
}
