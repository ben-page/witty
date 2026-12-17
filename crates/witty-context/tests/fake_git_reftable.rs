//! The defensive git wrapper on a reftable repository and on failed branch lookups.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use common::fake::{branch, discovery, fake_repo, unknown};
use common::{FakeClock, config, given, install_script};
use witty_context::GitProvider;
use witty_core::{Branch, ContextFact, ContextProvider};

#[test]
fn reftable_fallback_uses_abbrev_ref() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, git_dir) = fake_repo(tmp.path(), "r", "ref: refs/heads/.invalid\n");
    let mode = tmp.path().join("mode");
    let program = tmp.path().join("fake-git");
    install_script(
        &program,
        &format!(
            "m=$(cat '{mode}')\n\
             case \"$*\" in\n\
             *'--abbrev-ref HEAD'*) case $m in branch) echo topic ;; detached) echo HEAD ;; *) exit 128 ;; esac ;;\n\
             *'--short=7 HEAD'*) echo abc1234 ;;\n\
             *) {} ;;\n\
             esac",
            discovery(&root, &git_dir),
            mode = mode.display(),
        ),
    );
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));
    std::fs::write(&mode, "branch").unwrap();
    assert_eq!(branch(&mut p, &root), Branch::Named("topic".into()));
    std::fs::write(&mode, "detached").unwrap();
    assert_eq!(branch(&mut p, &root), Branch::Detached("abc1234".into()));
    std::fs::write(&mode, "unborn").unwrap();
    assert_eq!(branch(&mut p, &root), Branch::Unknown);
}

#[test]
fn a_failed_branch_lookup_is_unknown_and_a_clean_exit_is_an_unknown_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, git_dir) = fake_repo(tmp.path(), "r", "ref: refs/heads/.invalid\n");
    let mode = tmp.path().join("mode");
    let program = tmp.path().join("fake-git");
    install_script(
        &program,
        &format!(
            "m=$(cat '{mode}')\n\
             case \"$*\" in\n\
             *'--abbrev-ref HEAD'*) case $m in crash) kill -SEGV $$ ;; detached) echo HEAD ;; garbage) echo 'two words' ;; *) exit 128 ;; esac ;;\n\
             *'--short=7 HEAD'*) kill -SEGV $$ ;;\n\
             *) {} ;;\n\
             esac",
            discovery(&root, &git_dir),
            mode = mode.display(),
        ),
    );
    let clock = FakeClock::new();
    let mut p = GitProvider::with_config(config(&program, &clock));
    let mut at = |ms: u64, mode_name: &str| {
        std::fs::write(&mode, mode_name).unwrap();
        clock.set_ms(ms);
        p.resolve(&given(&root))
    };

    // A clean non-zero exit is an answer: the repository with an unknown branch.
    assert!(matches!(
        at(0, "unborn"),
        Ok(Some(ContextFact::Git(g))) if g.branch == Branch::Unknown
    ));
    // A crash is unknown, and the back-off time is what is left.
    assert_eq!(at(0, "crash"), unknown(5_000));
    assert_eq!(at(1_000, "crash"), unknown(4_000));
    // After it, output that is not understood backs off longer.
    assert_eq!(at(5_000, "garbage"), unknown(10_000));
    // The detached short-id lookup failing is unknown too.
    assert_eq!(at(15_000, "detached"), unknown(20_000));
}
