//! The git dir and common dir the provider gets from the real `git` are canonical even when the folder is reached
//! through a symlink, as the shell reports it: the provider's probes on them, and the host's checks of the files it
//! watches, may then refuse their whole mount.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod common;

use std::os::unix::fs::symlink;

use common::{canon, git, given, repo_with_commit};
use jetty_context::GitProvider;
use jetty_core::{ContextFact, ContextProvider};

/// Resolves `cwd` and gives the repo id and the watched files.
fn repo_and_watch(p: &mut GitProvider, cwd: &str) -> (String, Vec<String>) {
    let fact = match p.resolve(&given(cwd)) {
        Ok(Some(fact)) => fact,
        other => panic!("no context for {cwd}: {other:?}"),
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
