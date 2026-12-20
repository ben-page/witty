//! Real, isolated checkouts for branch and tag actions, plus `stashes` and `worktrees`.

use super::{apply, basis, git, prepare, repo, snapshot};
use std::{fs, path::PathBuf};
use tempfile::TempDir;
use witty_core::git::{
    RefKind, Snapshot,
    manage::{Details, Request as Action, Stash, Tag, Tree},
    write::{self, Prepared, Preview, Problem, Request, Success},
};
use witty_git::Git;

mod stashes;
mod worktrees;

struct Repo {
    home: TempDir,
    dir: PathBuf,
    reader: Git,
}

impl Repo {
    fn new() -> Self {
        let (home, reader) = repo();
        let dir = home.path().join("repo");
        fs::write(
            home.path().join(".gitconfig"),
            "[user]\nname = Witty test\nemail = nobody@example.invalid\n",
        )
        .unwrap();
        fs::write(dir.join("a"), "first\n").unwrap();
        git(&dir, &["add", "--", "a"]);
        git(&dir, &["commit", "-m", "base"]);
        Self { home, dir, reader }
    }

    fn board(&self) -> Snapshot {
        snapshot(&self.reader, &self.dir).1
    }

    fn preview(&self, action: Action) -> Result<Prepared, Problem> {
        let (id, board) = snapshot(&self.reader, &self.dir);
        prepare(&self.reader, &id, &basis(&board), &request(action))
    }

    fn run(&self, action: Action) -> Result<Success, Problem> {
        let (id, board) = snapshot(&self.reader, &self.dir);
        let base = basis(&board);
        let req = request(action);
        let plan = confirmed(prepare(&self.reader, &id, &base, &req)?);
        apply(&self.reader, &id, &base, &req, &plan)
    }

    fn change(&self, edit: &str) {
        fs::write(self.dir.join("a"), edit).unwrap();
    }

    fn row(&self, kind: RefKind, name: &str) -> u32 {
        row(&self.board(), kind, name)
    }

    fn head(&self) -> String {
        self.board().head.unwrap()
    }
}

fn row(board: &Snapshot, kind: RefKind, name: &str) -> u32 {
    (0u32..)
        .zip(&board.references)
        .find(|(_, r)| r.kind == kind && r.name.starts_with(name))
        .unwrap()
        .0
}

fn confirmed(prepared: Prepared) -> Preview {
    let Prepared::Confirm(p) = prepared else {
        panic!("expected a write preview")
    };
    p
}

fn request(action: Action) -> Request {
    Request::Manage(Box::new(action))
}

#[test]
fn branch_lifecycle_respects_dirty_worktrees_and_local_protection() {
    let repo = Repo::new();
    let at = repo.head();
    repo.run(Action::Branch {
        name: "guest".into(),
        at: at.clone(),
        switch: false,
    })
    .unwrap();
    let guest = repo.row(RefKind::Branch, "guest");
    let main = repo.row(RefKind::Branch, "main");
    assert!(
        repo.preview(Action::Rename {
            row: main,
            name: "other".into()
        })
        .is_err()
    );
    repo.run(Action::Protect {
        row: guest,
        enabled: Some(true),
    })
    .unwrap();
    assert!(repo.preview(Action::Delete(guest)).is_err());
    repo.run(Action::Protect {
        row: guest,
        enabled: Some(false),
    })
    .unwrap();
    repo.change("dirty");
    let problem = repo.preview(Action::Switch(guest)).unwrap_err();
    assert!(problem.message.to_lowercase().contains("stash"));
    assert_eq!(repo.board().branch, "main");
    repo.change("first\n");
    repo.run(Action::Rename {
        row: guest,
        name: "topic".into(),
    })
    .unwrap();
    let topic = repo.row(RefKind::Branch, "topic");
    repo.run(Action::Switch(topic)).unwrap();
    assert_eq!(repo.board().branch, "topic");
    assert!(repo.preview(Action::Delete(topic)).is_err());
    repo.run(Action::Detach(at)).unwrap();
    assert!(repo.board().branch.starts_with('@'));
    repo.run(Action::Delete(topic)).unwrap();
    assert_eq!(git(&repo.dir, &["branch", "--list", "topic"]), "");
}

#[test]
fn annotated_tags_cannot_be_deleted_after_retagging_the_same_commit() {
    let repo = Repo::new();
    let at = repo.head();
    for (name, tag) in [
        ("plain", Tag::Lightweight),
        ("v1", Tag::Annotated("first".into())),
    ] {
        repo.run(Action::Tag {
            name: name.into(),
            at: at.clone(),
            tag,
        })
        .unwrap();
    }
    assert_eq!(
        git(&repo.dir, &["cat-file", "-t", "refs/tags/plain"]),
        "commit"
    );
    assert_eq!(git(&repo.dir, &["cat-file", "-t", "refs/tags/v1"]), "tag");
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let base = basis(&board);
    let req = request(Action::Delete(row(&board, RefKind::Tag, "v1")));
    let plan = confirmed(prepare(&repo.reader, &id, &base, &req).unwrap());
    git(
        &repo.dir,
        &["tag", "--force", "-a", "-m", "new message", "v1"],
    );
    assert!(apply(&repo.reader, &id, &base, &req, &plan).is_err());
    assert_eq!(git(&repo.dir, &["tag", "--list", "v1"]), "v1");
    repo.run(Action::Delete(repo.row(RefKind::Tag, "v1")))
        .unwrap();
    assert_eq!(git(&repo.dir, &["tag", "--list"]), "plain");
}

#[test]
fn unsafe_ref_names_and_ambiguous_checkouts_never_run() {
    let repo = Repo::new();
    let at = repo.head();
    for name in [
        "--help",
        "HEAD",
        "@{-1}",
        "refs/tags/demo",
        "topic..base",
        &at,
    ] {
        assert!(
            repo.preview(Action::Branch {
                name: name.into(),
                at: at.clone(),
                switch: false
            })
            .is_err()
        );
    }
    git(&repo.dir, &["branch", "guest"]);
    git(&repo.dir, &["tag", "guest"]);
    assert!(
        repo.preview(Action::Switch(repo.row(RefKind::Branch, "guest")))
            .is_err()
    );
    assert_eq!(repo.board().branch, "main");
}

#[test]
fn a_rejected_signature_does_not_create_an_unsigned_tag() {
    let repo = Repo::new();
    fs::write(
        repo.home.path().join(".gitconfig"),
        "[user]\nname = Witty test\nemail = test@example.invalid\n[gpg]\nprogram = /bin/false\n",
    )
    .unwrap();
    let error = repo
        .run(Action::Tag {
            name: "signed".into(),
            at: repo.head(),
            tag: Tag::Signed("sensitive draft".into()),
        })
        .unwrap_err();
    assert!(!error.message.contains("sensitive draft"));
    assert!(git(&repo.dir, &["tag", "--list"]).is_empty());
}

#[test]
fn local_tracking_and_remote_checkout_never_edit_the_remote() {
    let repo = Repo::new();
    fs::write(
        repo.home.path().join(".gitconfig"),
        "[remote \"example\"]\nfetch = +refs/heads/*:refs/remotes/example/*\n",
    )
    .unwrap();
    git(
        &repo.dir,
        &["update-ref", "refs/remotes/example/topic", &repo.head()],
    );
    let remote = repo.row(RefKind::RemoteBranch, "example/topic");
    repo.run(Action::Track {
        remote,
        local: repo.row(RefKind::Branch, "main"),
    })
    .unwrap();
    assert_eq!(git(&repo.dir, &["config", "branch.main.remote"]), "example");
    repo.run(Action::Checkout {
        remote,
        name: "tracked".into(),
    })
    .unwrap();
    assert_eq!(repo.board().branch, "tracked");
    repo.run(Action::Delete(
        repo.row(RefKind::RemoteBranch, "example/topic"),
    ))
    .unwrap();
    assert!(git(&repo.dir, &["branch", "--remotes"]).is_empty());
    assert_eq!(repo.board().branch, "tracked");
}

#[test]
fn checkout_and_detach_preserve_ignored_files_colliding_with_the_target() {
    let repo = Repo::new();
    git(&repo.dir, &["switch", "-c", "topic"]);
    fs::write(repo.dir.join("personal"), "topic\n").unwrap();
    git(&repo.dir, &["add", "personal"]);
    git(&repo.dir, &["commit", "-m", "other"]);
    let target = repo.head();
    git(&repo.dir, &["switch", "main"]);
    fs::write(repo.dir.join(".git/info/exclude"), "personal\n").unwrap();
    fs::write(repo.dir.join("personal"), "private\n").unwrap();
    let topic = repo.row(RefKind::Branch, "topic");
    for action in [
        Action::Switch(topic),
        Action::Detach(target.clone()),
        Action::Branch {
            name: "alternative".into(),
            at: target,
            switch: true,
        },
    ] {
        assert!(repo.run(action).is_err());
        assert_eq!(repo.board().branch, "main");
        assert_eq!(
            fs::read_to_string(repo.dir.join("personal")).unwrap(),
            "private\n"
        );
    }
}

#[test]
fn inactive_fast_forward_checks_both_tips_and_never_switches_the_checkout() {
    let repo = Repo::new();
    let base = repo.head();
    git(&repo.dir, &["branch", "topic"]);
    git(&repo.dir, &["commit", "--allow-empty", "-m", "next"]);
    let tip = repo.head();
    let tracking = "refs/remotes/origin/topic";
    git(&repo.dir, &["update-ref", tracking, &tip]);
    let (id, board) = snapshot(&repo.reader, &repo.dir);
    let remote = row(&board, RefKind::RemoteBranch, "origin/topic");
    let local = row(&board, RefKind::Branch, "topic");
    let action = Action::FastForward { local, remote };
    let basis = basis(&board);
    let req = request(action.clone());
    let plan = confirmed(prepare(&repo.reader, &id, &basis, &req).unwrap());
    git(&repo.dir, &["update-ref", tracking, &base]);
    assert!(apply(&repo.reader, &id, &basis, &req, &plan).is_err());
    git(&repo.dir, &["update-ref", tracking, &tip]);
    repo.change("uncommitted");
    repo.run(action.clone()).unwrap();
    assert_eq!(git(&repo.dir, &["rev-parse", "topic"]), tip);
    assert_eq!(repo.board().branch, "main");
    assert_eq!(
        fs::read_to_string(repo.dir.join("a")).unwrap(),
        "uncommitted"
    );
    git(&repo.dir, &["update-ref", tracking, &base]);
    assert!(repo.preview(action).is_err());
    git(&repo.dir, &["commit", "--allow-empty", "-m", "another"]);
    git(&repo.dir, &["update-ref", tracking, "HEAD"]);
    git(&repo.dir, &["worktree", "add", "../other", "topic"]);
    assert!(repo.preview(Action::FastForward { local, remote }).is_err());
}

#[test]
fn tag_details_distinguish_direct_refs_and_annotated_objects() {
    let repo = Repo::new();
    git(&repo.dir, &["tag", "direct"]);
    git(&repo.dir, &["tag", "-a", "-m", "release notes", "release"]);
    for (name, expected) in [("direct", "Lightweight"), ("release", "release notes")] {
        let row = repo.row(RefKind::Tag, name);
        let Prepared::Details(write::Details::Manage(details)) =
            repo.preview(Action::InspectTag(row)).unwrap()
        else {
            panic!()
        };
        assert!(
            matches!(*details,Details::Tag{row: actual, ref text} if row == actual && text.contains(expected))
        );
    }
}
