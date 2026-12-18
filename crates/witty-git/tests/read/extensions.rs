//! Isolated checkouts, local signing and synthetic optional commands. No external services.

use super::{apply, basis, environment, git, prepare, repo, snapshot};
use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;
use witty_core::git::{
    RefKind,
    extensions::{Details, Flow, Lfs, Module, Request as Action},
    write::{self, Prepared, Problem, Request, Success},
};
use witty_git::Git;

struct Repo {
    home: TempDir,
    dir: PathBuf,
    reader: Git,
}

impl Repo {
    fn new() -> Self {
        let (home, _) = repo();
        let dir = home.path().join("repo");
        let mut env = environment(home.path());
        env.push((
            "PATH".into(),
            std::env::join_paths(
                std::iter::once(home.path().to_owned())
                    .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        ));
        let reader = Git::new(env);
        git(&dir, &["commit", "--allow-empty", "-m", "base"]);
        Self { home, dir, reader }
    }

    fn helper(&self, name: &str, script: &str) {
        let path = self.home.path().join(name);
        fs::write(&path, format!("#!/bin/sh\nset -eu\n{script}")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn inspect(&self, action: Action) -> Result<Prepared, Problem> {
        let (id, s) = snapshot(&self.reader, &self.dir);
        prepare(
            &self.reader,
            &id,
            &basis(&s),
            &Request::Extensions(Box::new(action)),
        )
    }

    fn details(&self, action: Action) -> Details {
        let Prepared::Details(write::Details::Extensions(ans)) = self.inspect(action).unwrap()
        else {
            panic!("expected details")
        };
        *ans
    }

    fn run(&self, action: Action, between: impl FnOnce()) -> Result<Success, Problem> {
        let (id, s) = snapshot(&self.reader, &self.dir);
        let base = basis(&s);
        let req = Request::Extensions(Box::new(action));
        let Prepared::Confirm(plan) = prepare(&self.reader, &id, &base, &req)? else {
            panic!("expected preview")
        };
        between();
        apply(&self.reader, &id, &base, &req, &plan)
    }
}

#[test]
fn linked_checkout_returns_to_parent_and_updates_only_trusted_clean_child() {
    let mut r = Repo::new();
    let source = r.home.path().join("other");
    git(r.home.path(), &["clone", "repo", "other"]);
    git(
        &r.dir,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            source.to_str().unwrap(),
            "a child",
        ],
    );
    git(&r.dir, &["commit", "-am", "add"]);
    git(&r.dir, &["submodule", "deinit", "--", "a child"]);
    let parent = r.home.path().join("linked");
    git(&r.dir, &["worktree", "add", parent.to_str().unwrap()]);
    r.dir = parent.clone();
    r.run(Action::Submodule(0, Module::Init), || {}).unwrap();
    git(
        &r.dir,
        &["-c", "protocol.file.allow=always", "submodule", "update"],
    );
    let child = parent.join("a child");
    assert!(r.inspect(Action::Submodule(0, Module::Update)).is_err());
    r.dir = child.clone();
    assert!(
        matches!(r.details(Action::Parent), Details::Parent(Some(path)) if Path::new(&path)==parent)
    );
    git(&child, &["commit", "--allow-empty", "-m", "local"]);
    r.dir = parent;
    r.run(Action::Submodule(0, Module::Sync), || {}).unwrap();
    let local = git(&child, &["rev-parse", "HEAD"]);
    assert!(
        r.run(Action::Submodule(0, Module::Update), || fs::write(
            child.join("draft"),
            "keep"
        )
        .unwrap())
            .is_err()
    );
    assert_eq!(git(&child, &["rev-parse", "HEAD"]), local);
    fs::remove_file(child.join("draft")).unwrap();
    r.run(Action::Submodule(0, Module::Update), || {}).unwrap();
    assert_eq!(
        git(&child, &["rev-parse", "HEAD"]),
        git(&source, &["rev-parse", "HEAD"])
    );
}

#[test]
fn submodule_unsafe_urls_are_never_exposed_in_previews() {
    let r = Repo::new();
    fs::write(
        r.dir.join(".gitmodules"),
        "[submodule \"lib\"]\npath = lib\nurl = https://private@example.invalid/repo\n",
    )
    .unwrap();
    git(&r.dir, &["add", ".gitmodules"]);
    git(
        &r.dir,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{},lib", git(&r.dir, &["rev-parse", "HEAD"])),
        ],
    );
    let err = r.inspect(Action::Submodule(0, Module::Init)).unwrap_err();
    assert!(!err.message.contains("private"));
}

#[test]
fn unsigned_commit_and_ssh_signed_tag_report_distinct_verification() {
    let r = Repo::new();
    let head = git(&r.dir, &["rev-parse", "HEAD"]);
    assert!(
        matches!(r.details(Action::Commit(head)),Details::Signature{status,..} if status.contains("Unsigned"))
    );
    let key = r.home.path().join("test_key");
    assert!(
        Command::new("ssh-keygen")
            .env_clear()
            .envs(environment(r.home.path()))
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&key)
            .status()
            .unwrap()
            .success()
    );
    let signers = r.home.path().join("allowed");
    fs::write(
        &signers,
        format!(
            "tester {}",
            fs::read_to_string(key.with_extension("pub")).unwrap()
        ),
    )
    .unwrap();
    git(&r.dir, &["config", "gpg.format", "ssh"]);
    git(
        &r.dir,
        &["config", "user.signingkey", key.to_str().unwrap()],
    );
    git(
        &r.dir,
        &[
            "config",
            "gpg.ssh.allowedSignersFile",
            signers.to_str().unwrap(),
        ],
    );
    git(&r.dir, &["tag", "-s", "-m", "release", "v1"]);
    let (_, s) = snapshot(&r.reader, &r.dir);
    let row = (0u32..)
        .zip(&s.references)
        .find(|(_, v)| v.kind == RefKind::Tag)
        .unwrap()
        .0;
    assert!(
        matches!(r.details(Action::Tag(row)),Details::Signature{status,..} if status.contains("Verified"))
    );
    git(&r.dir, &["config", "gpg.ssh.program", "/no-such-tool"]);
    assert!(
        matches!(r.details(Action::Tag(row)),Details::Signature{status,..} if status.contains("ssh-keygen"))
    );
}

#[test]
fn lfs_tracks_literal_args_rechecks_attributes_and_handles_a_locked_file() {
    let r = Repo::new();
    r.helper(
        "git-lfs",
        r#"case "$1" in
    version) echo git-lfs/3.6 ;;
    env) echo 'Endpoint=https://peer.invalid/repo.git/info/lfs (auth=none)' ;;
    lock) echo "already locked by secret" >&2; exit 2 ;;
    locks) printf 'movie A.mov\tArtist\tID:42\n' ;;
    *) printf '%s\n' "$@" > "$HOME/args" ;;
    esac"#,
    );
    git(
        &r.dir,
        &["remote", "add", "origin", "https://peer.invalid/repo.git"],
    );
    let attrs = r.dir.join(".gitattributes");
    let track = Action::Track("art *.png".into());
    assert!(
        r.run(track.clone(), || fs::write(&attrs, "changed\n").unwrap())
            .is_err()
    );
    assert!(!r.home.path().join("args").exists());
    r.run(track, || {}).unwrap();
    let args = || fs::read_to_string(r.home.path().join("args")).unwrap();
    assert_eq!(args(), "track\n--\nart *.png\n");
    let lfs = |action| Action::Lfs("origin".into(), action);
    let err = r
        .run(lfs(Lfs::Lock("movie A.mov".into())), || {})
        .unwrap_err();
    assert!(!err.message.contains("secret"));
    assert!(err.message.contains("lock"));
    let locks = r.run(lfs(Lfs::Locks), || {}).unwrap();
    assert!(locks.detail.contains("movie A.mov") && locks.detail.contains("Artist"));
    r.run(lfs(Lfs::Unlock("movie A.mov".into())), || {})
        .unwrap();
    assert_eq!(args(), "unlock\n--remote=origin\n--\nmovie A.mov\n");
    r.run(lfs(Lfs::Fetch), || {}).unwrap();
    assert!(args().starts_with("fetch\norigin\n"));
    assert!(r.inspect(lfs(Lfs::Pull)).is_err());
    git(&r.dir, &["add", ".gitattributes"]);
    git(&r.dir, &["commit", "-m", "attributes"]);
    r.run(lfs(Lfs::Pull), || {}).unwrap();
    assert_eq!(args(), "pull\norigin\n");
    assert!(r.inspect(lfs(Lfs::Unlock("../escape".into()))).is_err());
    assert!(
        r.run(lfs(Lfs::Fetch), || {
            git(
                &r.dir,
                &["remote", "set-url", "origin", "https://other.invalid/repo"],
            );
        })
        .is_err()
    );
}

#[test]
fn missing_helpers_report_installation_and_never_run_aliases() {
    let r = Repo::new();
    for (helper, req) in [
        ("flow", Action::InitFlow),
        ("lfs", Action::Track("*.png".into())),
    ] {
        r.helper(&format!("git-{helper}"), "exit 1");
        let err = r.inspect(req.clone()).unwrap_err();
        r.helper(&format!("git-{helper}"), "echo version");
        git(
            &r.dir,
            &[
                "config",
                &format!("alias.{helper}"),
                "!touch should-not-run",
            ],
        );
        assert!(r.inspect(req).is_err());
        assert!(!r.dir.join("should-not-run").exists());
        assert!(err.message.contains("Install"), "{err:?}");
    }
}

#[test]
fn git_flow_checks_config_and_refs_before_start_and_finish() {
    let r = Repo::new();
    r.helper("git-flow",r#"if [ "$1" = version ]; then echo '1.12.3 (AVH Edition)'; else printf '%s\n' "$@" > "$HOME/args"; fi"#);
    r.run(Action::InitFlow, || {}).unwrap();
    let args = || fs::read_to_string(r.home.path().join("args")).unwrap();
    assert_eq!(args(), "init\n-d\n");
    git(&r.dir, &["branch", "develop"]);
    for (key, value) in [
        ("branch.master", "main"),
        ("branch.develop", "develop"),
        ("prefix.feature", "topic/"),
    ] {
        git(&r.dir, &["config", &format!("gitflow.{key}"), value]);
    }
    let start = Action::Start(Flow::Feature, "orders".into());
    r.run(start, || {}).unwrap();
    assert_eq!(args(), "feature\nstart\norders\n");
    git(&r.dir, &["switch", "-c", "topic/orders"]);
    let finish = Action::Finish(Flow::Feature, "orders".into());
    assert!(
        r.run(finish.clone(), || {
            git(&r.dir, &["branch", "-m", "develop", "next"]);
        })
        .is_err()
    );
    git(&r.dir, &["branch", "-m", "next", "develop"]);
    git(
        &r.dir,
        &["config", "gitflow.branch.topic/orders.base", "main"],
    );
    assert!(r.inspect(finish.clone()).is_err());
    git(
        &r.dir,
        &["config", "gitflow.branch.topic/orders.base", "develop"],
    );
    r.run(finish, || {}).unwrap();
    assert_eq!(args(), "feature\nfinish\n--keep\norders\n");
    assert!(
        r.inspect(Action::Start(Flow::Release, "-bad".into()))
            .is_err()
    );
}

#[test]
fn relative_submodule_urls_are_resolved_against_the_reviewed_remote() {
    let r = Repo::new();
    git(
        &r.dir,
        &[
            "remote",
            "add",
            "origin",
            "https://peer.invalid/team/parent.git",
        ],
    );
    fs::write(
        r.dir.join(".gitmodules"),
        "[submodule \"lib\"]\npath = lib\nurl = ../lib.git\n",
    )
    .unwrap();
    git(&r.dir, &["add", ".gitmodules"]);
    git(
        &r.dir,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{},lib", git(&r.dir, &["rev-parse", "HEAD"])),
        ],
    );
    let req = Action::Submodule(0, Module::Init);
    let Prepared::Confirm(p) = r.inspect(req.clone()).unwrap() else {
        panic!()
    };
    assert!(p.description.contains("https://peer.invalid/team/lib.git"));
    assert!(
        r.run(req.clone(), || {
            git(
                &r.dir,
                &[
                    "remote",
                    "set-url",
                    "origin",
                    "https://peer.invalid/elsewhere/parent.git",
                ],
            );
        })
        .is_err()
    );
    assert!(
        r.run(req.clone(), || {
            git(
                &r.dir,
                &[
                    "config",
                    "--file=.gitmodules",
                    "submodule.lib.update",
                    "merge",
                ],
            );
            git(&r.dir, &["add", ".gitmodules"]);
        })
        .is_err()
    );
    r.run(req, || {}).unwrap();
    assert_eq!(
        git(&r.dir, &["config", "submodule.lib.url"]),
        "https://peer.invalid/elsewhere/lib.git"
    );
}
