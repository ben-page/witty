//! New repositories have no approved parent checkout. Tests use only isolated local peers.

use super::super::{environment, git, repo};
use std::{
    fs,
    path::{Path, PathBuf},
};
use witty_core::git::{
    Reader,
    remote::Request as Remote,
    write::{Basis, Control, Prepared, Preview, Problem, Request, Success},
};
use witty_git::Git;

fn new(dest: &Path, source: Option<&str>, branch: &str) -> Request {
    Request::Remote(Box::new(Remote::New {
        path: dest.to_str().unwrap().into(),
        source: source.map(str::to_owned),
        branch: branch.into(),
    }))
}

fn plan(git: &Git, request: &Request) -> Result<Preview, Problem> {
    let Prepared::Confirm(p) =
        git.writer()
            .unwrap()
            .prepare(None, &Basis::default(), request, &())?
    else {
        panic!()
    };
    Ok(p)
}

fn execute(git: &Git, request: &Request, p: &Preview, c: &dyn Control) -> Result<Success, Problem> {
    git.writer()
        .unwrap()
        .apply(None, &Basis::default(), request, p, c)
}

#[test]
fn init_reserves_a_new_folder_only_after_confirmation_and_pins_the_branch() {
    let (tmp, runner) = repo();
    let dest = tmp.path().join("space and − sign");
    let req = new(&dest, None, "topic/test");
    let p = plan(&runner, &req).unwrap();
    assert!(!dest.exists());
    assert!(p.description.contains("topic/test") && p.description.contains(dest.to_str().unwrap()));
    let success = execute(&runner, &req, &p, &()).unwrap();
    assert_eq!(success.open.as_deref(), dest.to_str());
    assert_eq!(
        git(&dest, &["symbolic-ref", "HEAD"]),
        "refs/heads/topic/test"
    );
    assert!(execute(&runner, &req, &p, &()).is_err());
}

#[test]
fn clone_local_peer_selects_branch_and_does_not_discover_an_unapproved_parent_config() {
    let (tmp, runner) = repo();
    let parent = tmp.path().join("repo");
    // A malformed local config would break discovery. It must be outside Git's ceiling.
    fs::write(parent.join(".git/config"), "malformed configuration\n").unwrap();
    let source = tmp.path().join("source");
    git(tmp.path(), &["init", "-b", "main", "source"]);
    git(&source, &["commit", "--allow-empty", "-m", "first"]);
    git(&source, &["switch", "-c", "topic"]);
    fs::write(source.join("marker"), b"topic\n").unwrap();
    git(&source, &["add", "--", "marker"]);
    git(&source, &["commit", "-m", "second"]);
    let expected = git(&source, &["rev-parse", "HEAD"]);
    git(&source, &["switch", "main"]);
    let dest = parent.join("clone");
    let req = new(&dest, Some(source.to_str().unwrap()), "topic");
    let p = plan(&runner, &req).unwrap();
    assert!(!dest.exists());
    let result = execute(&runner, &req, &p, &()).unwrap();
    assert_eq!(result.open.as_deref(), dest.to_str());
    assert_eq!(git(&dest, &["symbolic-ref", "HEAD"]), "refs/heads/topic");
    assert_eq!(git(&dest, &["rev-parse", "HEAD"]), expected);
    assert_eq!(fs::read(dest.join("marker")).unwrap(), b"topic\n");
}

#[test]
fn existing_files_symlinks_and_a_new_competitor_never_get_repurposed() {
    let (tmp, runner) = repo();
    let file = tmp.path().join("exists");
    fs::write(&file, b"owner").unwrap();
    let link = tmp.path().join("alias");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    for occupied in [&file, &link, &tmp.path().join("repo")] {
        assert!(plan(&runner, &new(occupied, None, "main")).is_err());
    }
    let raced = tmp.path().join("raced");
    let req = new(&raced, None, "main");
    let p = plan(&runner, &req).unwrap();
    fs::create_dir(&raced).unwrap();
    fs::write(raced.join("marker"), "owned").unwrap();
    assert!(execute(&runner, &req, &p, &()).is_err());
    assert_eq!(fs::read(raced.join("marker")).unwrap(), b"owned");
    assert!(!raced.join(".git").exists());
    assert_eq!(fs::read(file).unwrap(), b"owner");
}

#[test]
fn replacement_parent_and_different_confirmed_branch_fail_before_creation() {
    let (tmp, runner) = repo();
    let parent = tmp.path().join("base");
    fs::create_dir(&parent).unwrap();
    let dest = parent.join("new");
    let req = new(&dest, None, "main");
    let p = plan(&runner, &req).unwrap();
    assert!(execute(&runner, &new(&dest, None, "other"), &p, &()).is_err());
    fs::rename(&parent, tmp.path().join("old")).unwrap();
    fs::create_dir(&parent).unwrap();
    assert!(execute(&runner, &req, &p, &()).is_err());
    assert!(!dest.exists());
}

struct Cancel {
    after: Option<PathBuf>,
}

impl Control for Cancel {
    fn cancelled(&self) -> bool {
        self.after.as_ref().is_none_or(|p| p.exists())
    }
}

#[test]
fn cancellation_before_and_after_reservation_never_creates_a_git_directory() {
    let (tmp, runner) = repo();
    let dest = tmp.path().join("cancel");
    let req = new(&dest, None, "main");
    let p = plan(&runner, &req).unwrap();
    assert!(execute(&runner, &req, &p, &Cancel { after: None }).is_err());
    assert!(!dest.exists());
    assert!(
        execute(
            &runner,
            &req,
            &p,
            &Cancel {
                after: Some(dest.clone())
            }
        )
        .is_err()
    );
    assert!(!dest.exists());
}

/// The environment of `dir` with `script` in Git's place.
fn with_git(dir: &Path, script: &str) -> Git {
    use std::os::unix::fs::PermissionsExt as _;
    let bin = dir.join("bin");
    fs::create_dir(&bin).unwrap();
    let program = bin.join("git");
    fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let mut env = environment(dir);
    env.retain(|(k, _)| k != "PATH");
    env.push(("PATH".into(), bin.into()));
    Git::new(env)
}

#[test]
fn a_git_that_is_too_old_or_missing_is_found_out_before_anything_is_made() {
    let (tmp, runner) = repo();
    let source = tmp.path().join("repo");
    let old = with_git(
        tmp.path(),
        "[ \"$1\" = version ] && { echo 'git version 2.43.0'; exit 0; }; echo 'unknown option' >&2; exit 129",
    );
    let missing = Git::new([("PATH".into(), "/nonexistent".into())]);
    for source in [None, source.to_str()] {
        let dest = tmp.path().join("new");
        let req = new(&dest, source, "");
        let p = plan(&runner, &req).unwrap();
        for (git, says) in [(&old, "need Git 2.45"), (&missing, "Git")] {
            for err in [
                plan(git, &req).unwrap_err(),
                // Git was replaced after the review.
                execute(git, &req, &p, &()).unwrap_err(),
            ] {
                assert!(err.message.contains(says), "{}", err.message);
                assert!(!err.message.contains("reserved"), "{}", err.message);
            }
            assert!(!dest.exists());
        }
    }
}

#[test]
fn a_failed_clone_leaves_no_empty_folder_and_removes_no_files() {
    let (tmp, _) = repo();
    let dest = tmp.path().join("new");
    let req = new(&dest, Some("/nonexistent/source"), "");
    let runner = Git::new(environment(tmp.path()));
    let p = plan(&runner, &req).unwrap();
    let err = execute(&runner, &req, &p, &()).unwrap_err();
    assert!(!err.uncertain && !err.message.contains("reserved"));
    assert!(!dest.exists());
    // A Git that fails and leaves something behind: kept, and the message says so.
    let leaves = with_git(
        tmp.path(),
        "case \"$*\" in version) echo 'git version 2.98.0';; *--get-url*) echo /nonexistent/source;; *) cd \"${12}\" && echo partial > file; exit 128;; esac",
    );
    let err = execute(&leaves, &req, &p, &()).unwrap_err();
    assert!(err.message.contains("reserved"), "{}", err.message);
    assert_eq!(fs::read(dest.join("file")).unwrap(), b"partial\n");
}

#[test]
fn a_folder_that_took_the_reserved_ones_place_is_kept() {
    struct Swap(PathBuf);
    impl Control for Swap {
        fn progress(&self, _: &str) {
            fs::rename(&self.0, self.0.with_extension("moved")).unwrap();
            fs::create_dir(&self.0).unwrap();
        }
    }
    let (tmp, runner) = repo();
    let dest = tmp.path().join("new");
    let req = new(&dest, None, "main");
    let p = plan(&runner, &req).unwrap();
    let err = execute(&runner, &req, &p, &Swap(dest.clone())).unwrap_err();
    assert!(err.message.contains("reserved"), "{}", err.message);
    assert!(dest.is_dir() && dest.with_extension("moved").is_dir());
}

#[test]
fn unsafe_inputs_are_refused_without_spawning_a_transport() {
    let (tmp, runner) = repo();
    let dest = tmp.path().join("secret");
    for url in [
        "https://example.invalid/repo?token=private",
        "ext::x",
        "ssh://user:pass@example.invalid/repo",
        "--config",
    ] {
        assert!(plan(&runner, &new(&dest, Some(url), "main")).is_err());
    }
    for branch in ["--upload-pack=evil", "no..ref", "HEAD", "refs/heads/branch"] {
        assert!(plan(&runner, &new(&dest, None, branch)).is_err());
    }
    assert!(!dest.exists());
}

#[test]
fn git_url_rewrites_and_disallowed_transports_are_checked_without_network_access() {
    for config in [
        "[url \"file:///\"]\n    insteadOf = /",
        "[protocol \"file\"]\n    allow = never",
    ] {
        let (tmp, _) = repo();
        let dest = tmp.path().join("blocked");
        fs::write(tmp.path().join(".gitconfig"), config).unwrap();
        let runner = Git::new(environment(tmp.path()));
        let source = tmp.path().join("repo");
        let req = new(&dest, source.to_str(), "");
        let p = plan(&runner, &req).unwrap();
        let err = execute(&runner, &req, &p, &()).unwrap_err();
        assert!(!err.message.contains("file:///"));
        assert!(!dest.exists());
    }
}

struct CompetingFile(PathBuf);
impl Control for CompetingFile {
    fn progress(&self, _: &str) {
        if self.0.is_dir() {
            fs::write(self.0.join("marker"), "kept").unwrap();
        }
    }
}

#[test]
fn a_file_added_after_reservation_cannot_become_part_of_an_init() {
    let (tmp, runner) = repo();
    let dest = tmp.path().join("competing");
    let req = new(&dest, None, "main");
    let p = plan(&runner, &req).unwrap();
    assert!(execute(&runner, &req, &p, &CompetingFile(dest.clone())).is_err());
    assert!(!dest.join(".git").exists());
    assert_eq!(fs::read(dest.join("marker")).unwrap(), b"kept");
}

#[test]
fn a_tag_checkout_never_passes_as_the_requested_branch() {
    let (tmp, runner) = repo();
    let source = tmp.path().join("repo");
    git(&source, &["commit", "--allow-empty", "-m", "fixture"]);
    git(&source, &["tag", "release"]);
    let dest = tmp.path().join("checkout");
    let req = new(&dest, source.to_str(), "release");
    let p = plan(&runner, &req).unwrap();
    let err = execute(&runner, &req, &p, &()).unwrap_err();
    assert!(err.uncertain && err.message.contains("branch"));
    assert!(dest.join(".git").is_dir());
}
