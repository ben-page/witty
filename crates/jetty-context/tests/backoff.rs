//! The git back-off is kept per folder (#609): one folder's answer does not
//! clear another folder's back-off, and one folder's failure does not suspend
//! `git` in another folder of the same repo.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::{FakeClock, canon, config, given, install_script, line_count};
use jetty_context::GitProvider;
use jetty_core::{Branch, ContextFact, ContextProvider, ContextRetry};

/// reftable's placeholder `HEAD`: every resolve asks `git` for the branch.
const PLACEHOLDER: &str = "ref: refs/heads/.invalid\n";

/// One repo with two worktrees and a fake `git` that answers for both.
struct Repo {
    _tmp: tempfile::TempDir,
    /// Folder A: a linked worktree, git dir `<common>/worktrees/a`.
    a: String,
    /// Folder B: the main worktree, git dir `<common>`.
    b: String,
    /// `<common>/HEAD`, B's `HEAD`.
    b_head: PathBuf,
    /// `<common>/worktrees/a/HEAD`, A's `HEAD`.
    a_head: PathBuf,
    program: PathBuf,
    /// One line per `git` run.
    count: PathBuf,
    /// A's and B's mode files.
    mode_a: PathBuf,
    mode_b: PathBuf,
}

/// The repo: A's `HEAD` is the placeholder, B's is `b_head`. The fake `git`
/// counts each run, prints the discovery of the folder after `-C`, and for
/// `--abbrev-ref HEAD` reads that folder's mode file: `ok` (or no file)
/// prints `topic`, `crash` dies by `SIGSEGV`. `lost` dies on every run.
fn repo(b_head: &str) -> Repo {
    let tmp = tempfile::tempdir().unwrap();
    let b = tmp.path().join("b");
    let a = tmp.path().join("a");
    let common = b.join(".git");
    let a_git = common.join("worktrees/a");
    std::fs::create_dir_all(&a_git).unwrap();
    std::fs::create_dir_all(&a).unwrap();
    std::fs::write(common.join("HEAD"), b_head).unwrap();
    std::fs::write(a_git.join("HEAD"), PLACEHOLDER).unwrap();
    let (a, b, common, a_git) = (canon(&a), canon(&b), canon(&common), canon(&a_git));
    std::fs::write(format!("{a}/.git"), format!("gitdir: {a_git}\n")).unwrap();
    let count = tmp.path().join("count");
    let program = tmp.path().join("fake-git");
    let mode = |name: &str| tmp.path().join(format!("mode-{name}"));
    install_script(
        &program,
        &format!(
            "c=; prev=\n\
             for w in \"$@\"; do [ \"$prev\" = -C ] && c=$w; prev=$w; done\n\
             echo x >> '{count}'\n\
             case \"$c\" in\n\
             '{a}') m=$(cat '{mode_a}' 2>/dev/null); gd='{a_git}' ;;\n\
             '{b}') m=$(cat '{mode_b}' 2>/dev/null); gd='{common}' ;;\n\
             *) exit 128 ;;\n\
             esac\n\
             [ \"$m\" = lost ] && kill -SEGV $$\n\
             case \"$*\" in\n\
             *'--abbrev-ref HEAD'*) case $m in crash) kill -SEGV $$ ;; *) echo topic ;; esac ;;\n\
             *) printf '%s\\n' \"$gd\" '{common}' false true \"$c\" ;;\n\
             esac",
            count = count.display(),
            mode_a = mode("a").display(),
            mode_b = mode("b").display(),
        ),
    );
    Repo {
        a_head: PathBuf::from(format!("{a_git}/HEAD")),
        b_head: PathBuf::from(format!("{common}/HEAD")),
        a,
        b,
        program,
        count,
        mode_a: mode("a"),
        mode_b: mode("b"),
        _tmp: tmp,
    }
}

fn set(mode: &Path, word: &str) {
    std::fs::write(mode, word).unwrap();
}

/// An unknown answer with `n` milliseconds left.
fn unknown(n: u64) -> Result<Option<ContextFact>, ContextRetry> {
    Err(ContextRetry {
        after: Duration::from_millis(n),
    })
}

fn branch(r: Result<Option<ContextFact>, ContextRetry>) -> Branch {
    match r {
        Ok(Some(ContextFact::Git(g))) => g.branch,
        other => panic!("expected a git context, got {other:?}"),
    }
}

/// A provider over `r`'s fake and `clock`.
fn provider(r: &Repo, clock: &FakeClock) -> GitProvider {
    GitProvider::with_config(config(&r.program, clock))
}

/// `cwd` resolved at `ms` milliseconds.
fn at(
    p: &mut GitProvider,
    clock: &FakeClock,
    ms: u64,
    cwd: &str,
) -> Result<Option<ContextFact>, ContextRetry> {
    clock.set_ms(ms);
    p.resolve(&given(cwd))
}

#[test]
fn a_full_answer_in_one_folder_keeps_another_folders_back_off() {
    let r = repo("ref: refs/heads/main\n");
    let clock = FakeClock::new();
    let mut p = provider(&r, &clock);
    assert_eq!(
        branch(at(&mut p, &clock, 0, &r.a)),
        Branch::Named("topic".into())
    );
    assert_eq!(
        branch(at(&mut p, &clock, 0, &r.b)),
        Branch::Named("main".into())
    );
    set(&r.mode_a, "crash");

    assert_eq!(at(&mut p, &clock, 0, &r.a), unknown(5_000));
    let runs = line_count(&r.count);
    assert_eq!(
        branch(at(&mut p, &clock, 1, &r.b)),
        Branch::Named("main".into()),
        "B's cached `HEAD` names its branch"
    );
    assert_eq!(line_count(&r.count), runs, "B's answer needs no git run");
    assert_eq!(
        at(&mut p, &clock, 2, &r.a),
        unknown(4_998),
        "B's full answer leaves A's back-off running"
    );
    assert_eq!(
        line_count(&r.count),
        runs,
        "A is still backing off: no git run"
    );
    assert_eq!(
        at(&mut p, &clock, 5_000, &r.a),
        unknown(10_000),
        "A's second failure doubles: B did not reset A's run of failures"
    );
    assert_eq!(line_count(&r.count), runs + 1);
}

#[test]
fn one_folders_failure_does_not_suspend_git_in_another() {
    let r = repo(PLACEHOLDER);
    let clock = FakeClock::new();
    let mut p = provider(&r, &clock);
    assert_eq!(
        branch(at(&mut p, &clock, 0, &r.a)),
        Branch::Named("topic".into())
    );
    assert_eq!(
        branch(at(&mut p, &clock, 0, &r.b)),
        Branch::Named("topic".into())
    );
    set(&r.mode_a, "crash");

    assert_eq!(at(&mut p, &clock, 0, &r.a), unknown(5_000));
    let runs = line_count(&r.count);
    assert_eq!(
        branch(at(&mut p, &clock, 1, &r.b)),
        Branch::Named("topic".into()),
        "A's failure says nothing about B: B still asks git"
    );
    assert_eq!(line_count(&r.count), runs + 1, "B ran git once");
}

#[test]
fn a_folders_answer_resets_only_its_own_back_off() {
    let r = repo(PLACEHOLDER);
    let clock = FakeClock::new();
    let mut p = provider(&r, &clock);
    set(&r.mode_a, "crash");
    set(&r.mode_b, "crash");

    assert_eq!(at(&mut p, &clock, 0, &r.a), unknown(5_000));
    assert_eq!(
        at(&mut p, &clock, 1, &r.b),
        unknown(5_000),
        "B's first failure starts its own back-off"
    );
    set(&r.mode_a, "ok");
    assert_eq!(
        branch(at(&mut p, &clock, 5_000, &r.a)),
        Branch::Named("topic".into())
    );
    let runs = line_count(&r.count);
    assert_eq!(
        at(&mut p, &clock, 5_001, &r.b),
        unknown(10_000),
        "B's second failure doubles: A's answer did not reset B's run of failures"
    );
    assert_eq!(line_count(&r.count), runs + 1, "B ran git once");
}

#[test]
fn one_folders_failed_discovery_does_not_suspend_another_folders_discovery() {
    let r = repo("ref: refs/heads/main\n");
    let clock = FakeClock::new();
    let mut p = provider(&r, &clock);
    assert_eq!(
        branch(at(&mut p, &clock, 0, &r.a)),
        Branch::Named("topic".into())
    );
    assert_eq!(
        branch(at(&mut p, &clock, 0, &r.b)),
        Branch::Named("main".into())
    );
    // Both cached discoveries miss from now on: neither `HEAD` reads.
    std::fs::remove_file(&r.a_head).unwrap();
    std::fs::remove_file(&r.b_head).unwrap();
    set(&r.mode_a, "lost");

    assert_eq!(
        at(&mut p, &clock, 0, &r.a),
        unknown(5_000),
        "A's discovery fails"
    );
    let runs = line_count(&r.count);
    assert_eq!(
        branch(at(&mut p, &clock, 1, &r.b)),
        Branch::Unknown,
        "A's failed discovery says nothing about B: B discovers again"
    );
    assert_eq!(line_count(&r.count), runs + 1, "B ran git once");
}
