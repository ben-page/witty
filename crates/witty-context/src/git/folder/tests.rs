//! The checks of a folder's paths: their back-off, which is their own, and what they leave alone.

use std::os::unix::fs::symlink;

use witty_core::{ContextFolder, ContextProvider};
use witty_platform::probe::COOL_DOWN_START;
use witty_platform::probe::test_support::{WAIT, guard_over};

use super::super::mount_tests::provider_on;
use super::super::parse::Discovery;
use super::super::{BACKOFF_START, Cached, GitProvider};
use super::check_key;
use crate::test_support::resolved;

/// A folder reached through a symlink, and its git dir.
struct Linked {
    _tmp: tempfile::TempDir,
    folder: ContextFolder,
    canonical: String,
    git_dir: String,
}

fn linked() -> Linked {
    let tmp = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(tmp.path()).unwrap();
    std::fs::create_dir_all(root.join("real")).unwrap();
    std::fs::create_dir_all(root.join("git")).unwrap();
    std::fs::write(root.join("git/HEAD"), "ref: refs/heads/main\n").unwrap();
    symlink(root.join("real"), root.join("link")).unwrap();
    let root = root.to_str().unwrap();
    let canonical = format!("{root}/real");
    Linked {
        folder: resolved(&format!("{root}/link"), &canonical),
        canonical,
        git_dir: format!("{root}/git"),
        _tmp: tmp,
    }
}

/// Seeds `p`'s cache with `at`'s canonical folder, so a lookup under it needs no git.
fn seed(p: &mut GitProvider, at: &Linked) {
    p.discoveries.insert(
        at.canonical.clone(),
        Cached {
            discovery: Discovery {
                git_dir: at.git_dir.clone(),
                common_dir: at.git_dir.clone(),
                worktree: Some(at.canonical.clone()),
            },
            walk_from: None,
            entries: None,
        },
    );
}

#[test]
fn a_path_that_answers_the_check_backs_off_from_the_start_again() {
    let at = linked();
    for stalled in [&at.canonical, &at.folder.logical] {
        let mut p = provider_on(guard_over(&["/"]));
        seed(&mut p, &at);
        for round in ["first", "second"] {
            let gate = p.stall_probes_under(stalled);
            let retry = p.resolve(&at.folder).expect_err("a stuck check is unknown");
            assert_eq!(retry.after, BACKOFF_START, "{round} stall of {stalled}");
            drop(gate);
            assert!(p.settle_probes(WAIT), "the stuck call ended");
            p.prober.advance_clock(COOL_DOWN_START);
            let fact = p.resolve(&at.folder).expect("both paths answer");
            assert!(fact.is_some(), "the folder is in a repo");
        }
    }
}

#[test]
fn a_path_that_answers_the_check_keeps_the_back_off_of_its_lookups() {
    let at = linked();
    let mut p = provider_on(guard_over(&["/"]));
    seed(&mut p, &at);
    // As when git failed in the folder under the name it was reported with.
    p.runner.failed(&at.folder.logical);
    assert!(p.resolve(&at.folder).expect("an answer").is_some());
    assert_eq!(p.runner.retry_after(&at.folder.logical), BACKOFF_START);

    // And under its canonical name, with git to be asked again.
    p.discoveries.clear();
    p.runner.failed(&at.canonical);
    let retry = p.resolve(&at.folder).expect_err("git is backing off");
    assert_eq!(retry.after, BACKOFF_START);
    assert!(p.runner.retry_after(&check_key(&at.canonical)).is_zero());
}

#[test]
fn a_path_that_answers_a_lookup_ends_its_checks_back_off() {
    let at = linked();
    let mut p = provider_on(guard_over(&["/"]));
    let key = check_key(&at.canonical);
    p.runner.failed(&key);
    // Both paths are equal, so no check is made; the folder check answers, and git is not started.
    p.runner.failed(&at.canonical);
    let folder = ContextFolder::canonical(at.canonical.clone());
    assert!(p.resolve(&folder).is_err(), "git is backing off");
    assert!(p.runner.retry_after(&key).is_zero());
}

#[test]
fn a_cached_answer_ends_the_checks_back_off() {
    let at = linked();
    let mut p = provider_on(guard_over(&["/"]));
    seed(&mut p, &at);
    for round in ["first", "second"] {
        let gate = p.stall_probes_under(&at.canonical);
        let retry = p.resolve(&at.folder).expect_err("a stuck check is unknown");
        assert_eq!(retry.after, BACKOFF_START, "{round} stall");
        drop(gate);
        assert!(p.settle_probes(WAIT), "the stuck call ended");
        p.prober.advance_clock(COOL_DOWN_START);
        // Both paths are equal, and the folder is its worktree's root: only the git dir is probed.
        let folder = ContextFolder::canonical(at.canonical.clone());
        assert!(matches!(p.resolve(&folder), Ok(Some(_))));
    }
}

#[test]
fn a_relative_canonical_path_is_not_touched() {
    let at = linked();
    let mut p = provider_on(guard_over(&["/"]));
    seed(&mut p, &at);
    let gate = p.stall_probes_under("real");
    let fact = p.resolve(&resolved(&at.folder.logical, "real"));
    assert!(matches!(fact, Ok(Some(_))), "{fact:?}");
    drop(gate);
}
