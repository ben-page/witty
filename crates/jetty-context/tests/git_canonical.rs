//! Which folder the provider looks up with the real `git`: the one the reported path leads to now, whatever the shell's
//! canonical folder is. The git dir and common dir it gets are canonical either way: the provider's probes on them,
//! and the host's checks of the files it watches, may then refuse their whole mount.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::os::unix::fs::symlink;
use std::path::Path;

use common::{
    FakeClock, canon, config, counting_git, git, given, line_count, repo_with_commit, resolved,
};
use jetty_context::GitProvider;
use jetty_core::{ContextFact, ContextFolder, ContextProvider};
use jetty_platform::probe::Prober;
use jetty_platform::probe::test_support::{TIMEOUT, WAIT, guard_over, stuck_canonical};

/// Resolves `cwd` and gives the repo id and the watched files.
fn repo_and_watch(p: &mut GitProvider, cwd: &str) -> (String, Vec<String>) {
    repo_and_watch_in(p, &given(cwd))
}

/// Resolves `folder` and gives the repo id and the watched files.
fn repo_and_watch_in(p: &mut GitProvider, folder: &ContextFolder) -> (String, Vec<String>) {
    let fact = match p.resolve(folder) {
        Ok(Some(fact)) => fact,
        other => panic!("no context for {folder:?}: {other:?}"),
    };
    let ContextFact::Git(g) = &fact else {
        panic!("not a git fact: {fact:?}");
    };
    (g.repo.as_str().to_owned(), p.watch(&fact))
}

#[test]
fn a_folder_reached_through_a_symlink_gets_canonical_git_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("real");
    repo_with_commit(&real.join("repo"));
    std::fs::create_dir_all(real.join("repo/sub")).unwrap();
    git(
        &real.join("repo"),
        &["worktree", "add", "-q", "../wt", "-b", "feat"],
    );
    symlink(&real, tmp.path().join("link")).unwrap();
    let link = format!("{}/link", tmp.path().display());
    let real = canon(&real);
    let mut p = GitProvider::new();

    for cwd in [format!("{link}/repo"), format!("{link}/repo/sub")] {
        let (repo, watch) = repo_and_watch(&mut p, &cwd);
        assert_eq!(repo, format!("{real}/repo/.git"), "{cwd}");
        assert_eq!(watch, vec![format!("{real}/repo/.git/HEAD")], "{cwd}");
    }
    let (repo, watch) = repo_and_watch(&mut p, &format!("{link}/wt"));
    assert_eq!(repo, format!("{real}/repo/.git"));
    assert_eq!(watch, vec![format!("{real}/repo/.git/worktrees/wt/HEAD")]);
}

#[test]
fn a_git_link_through_a_symlink_gets_canonical_git_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("real");
    repo_with_commit(&real);
    symlink(&real, tmp.path().join("link")).unwrap();
    // A `.git` symlink, and a `.git` file naming the git dir through the link.
    let by_symlink = tmp.path().join("by-symlink");
    std::fs::create_dir_all(&by_symlink).unwrap();
    symlink(tmp.path().join("link/.git"), by_symlink.join(".git")).unwrap();
    let by_file = tmp.path().join("by-file");
    std::fs::create_dir_all(&by_file).unwrap();
    let gitfile = format!("gitdir: {}/link/.git\n", tmp.path().display());
    std::fs::write(by_file.join(".git"), gitfile).unwrap();
    let real = canon(&real);
    let mut p = GitProvider::new();

    for cwd in [canon(&by_symlink), canon(&by_file)] {
        let (repo, watch) = repo_and_watch(&mut p, &cwd);
        assert_eq!(repo, format!("{real}/.git"), "{cwd}");
        assert_eq!(watch, vec![format!("{real}/.git/HEAD")], "{cwd}");
    }
}

/// Resolves `folder` and gives the repo id.
fn repo_of(p: &mut GitProvider, folder: &ContextFolder) -> String {
    repo_and_watch_in(p, folder).0
}

/// `path` as a string, its symlinks kept.
fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

#[test]
fn a_folder_and_its_symlink_share_one_discovery() {
    let tmp = tempfile::tempdir().unwrap();
    let real = tmp.path().join("real");
    repo_with_commit(&real.join("repo"));
    std::fs::create_dir_all(real.join("repo/sub")).unwrap();
    symlink(&real, tmp.path().join("link")).unwrap();
    let logical = text(&tmp.path().join("link/repo/sub"));
    let canonical = canon(&real.join("repo/sub"));
    let repo = canon(&real.join("repo/.git"));
    let count = tmp.path().join("count");
    let program = counting_git(tmp.path(), &count);
    let mut p = GitProvider::with_config(config(&program, &FakeClock::new()));

    for folder in [
        given(&logical),
        resolved(&logical, &canonical),
        ContextFolder::canonical(canonical),
    ] {
        assert_eq!(repo_of(&mut p, &folder), repo, "{folder:?}");
    }
    assert_eq!(line_count(&count), 1, "only the first lookup starts git");
}

#[test]
fn a_shell_in_another_folder_does_not_lend_its_repo() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    repo_with_commit(&a);
    repo_with_commit(&b);
    symlink(&a, tmp.path().join("link")).unwrap();
    let plain = tmp.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    let shell = canon(&b);
    let mut p = GitProvider::new();

    for logical in [canon(&a), text(&tmp.path().join("link"))] {
        assert_eq!(
            repo_of(&mut p, &resolved(&logical, &shell)),
            canon(&a.join(".git")),
            "{logical}"
        );
    }
    assert_eq!(p.resolve(&resolved(&canon(&plain), &shell)), Ok(None));
}

/// Points the symlink `link` at `target`, also when it exists.
fn point(link: &Path, target: &Path) {
    let _ = std::fs::remove_file(link);
    symlink(target, link).unwrap();
}

#[test]
fn a_re_pointed_link_is_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let repos = ["r1", "r2", "r3"].map(|name| tmp.path().join(name));
    for repo in &repos {
        repo_with_commit(repo);
    }
    let current = tmp.path().join("current");
    let logical = text(&current);
    // The shell stays in the first one.
    let known = resolved(&logical, &canon(&repos[0]));

    for asked in [
        [&known, &known, &known],
        [&given(&logical), &known, &given(&logical)],
        [&given(&logical); 3],
    ] {
        let mut p = GitProvider::new();
        for (folder, repo) in asked.into_iter().zip(&repos) {
            point(&current, repo);
            assert_eq!(
                repo_of(&mut p, folder),
                canon(&repo.join(".git")),
                "{folder:?}"
            );
        }
    }
}

#[test]
fn a_re_pointed_link_is_followed_once_its_canonical_folder_is_known() {
    let tmp = tempfile::tempdir().unwrap();
    let (r1, r2) = (tmp.path().join("r1"), tmp.path().join("r2"));
    repo_with_commit(&r1);
    repo_with_commit(&r2);
    let current = tmp.path().join("current");
    let logical = text(&current);
    let known = resolved(&logical, &canon(&r1));
    let mut p = GitProvider::new();

    point(&current, &r1);
    assert_eq!(repo_of(&mut p, &given(&logical)), canon(&r1.join(".git")));
    assert_eq!(repo_of(&mut p, &known), canon(&r1.join(".git")));
    point(&current, &r2);
    assert_eq!(repo_of(&mut p, &known), canon(&r2.join(".git")));
}

#[test]
fn a_canonical_folder_that_is_gone_falls_back() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    repo_with_commit(&repo);
    let gone = text(&tmp.path().join("gone"));
    let mut p = GitProvider::new();

    assert_eq!(
        repo_of(&mut p, &resolved(&canon(&repo), &gone)),
        canon(&repo.join(".git"))
    );
    let also_gone = text(&tmp.path().join("also-gone"));
    assert_eq!(p.resolve(&resolved(&also_gone, &gone)), Ok(None));
}

#[test]
fn a_known_folder_that_is_removed_has_no_context() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    repo_with_commit(&repo);
    let sub = repo.join("sub");
    std::fs::create_dir(&sub).unwrap();
    let folder = given(&canon(&sub));
    let mut p = GitProvider::new();
    assert_eq!(repo_of(&mut p, &folder), canon(&repo.join(".git")));

    std::fs::remove_dir(&sub).unwrap();
    assert_eq!(p.resolve(&folder), Ok(None));
}

#[test]
fn a_walk_that_comes_to_a_stuck_mount_is_unknown() {
    let tmp = tempfile::tempdir().unwrap();
    let root = canon(tmp.path());
    let repo = tmp.path().join("repo");
    repo_with_commit(&repo);
    std::fs::create_dir_all(repo.join("a/b")).unwrap();
    // The folder and the git dir are mounts of their own; `a`, which the walk looks in on its way up, is on `/`.
    let (folder, git_dir) = (canon(&repo.join("a/b")), canon(&repo.join(".git")));
    let guard = guard_over(&["/", &folder, &git_dir]);
    let mut other = Prober::with_guard(TIMEOUT, guard.clone());
    let clock = FakeClock::new();
    let cfg = config(Path::new("git"), &clock).with_probe_guard(guard);
    let mut p = GitProvider::with_config(cfg);
    let asked = ContextFolder::canonical(folder);

    let gate = stuck_canonical(&mut other, &format!("{root}/first"));
    assert!(p.resolve(&asked).is_err(), "the walk at discovery");
    drop(gate);
    assert!(other.settle(WAIT), "the stuck call ended");
    // The refused walk was a failure: past its back-off, git is asked again.
    clock.set_ms(5_000);
    assert_eq!(repo_of(&mut p, &asked), git_dir);
    let gate = stuck_canonical(&mut other, &format!("{root}/second"));
    assert!(p.resolve(&asked).is_err(), "the walk of a known folder");
    drop(gate);
    assert!(other.settle(WAIT), "the stuck call ended");
}
