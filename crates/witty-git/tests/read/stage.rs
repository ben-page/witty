//! End-to-end checks of status evidence, whole-file actions, `partial` patches and `commit` outcomes.

use super::{apply, basis, environment, file, git, prepare, read, repo, snapshot};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};
use tempfile::TempDir;
use witty_core::git::{
    Data, Identity, Query, Scope,
    stage::{Action, Author, Commit, Request, Selection},
    write::{Basis, Prepared, Preview, Problem, Request as Write, Success},
};
use witty_git::Git;

mod commit;
mod partial;

struct Checkout {
    home: TempDir,
    reader: Git,
    dir: PathBuf,
}

fn request(intent: Request) -> Write {
    Write::Stage(Box::new(intent))
}

impl Checkout {
    fn new() -> Self {
        let (home, reader) = repo();
        let dir = home.path().join("repo");
        Self { home, reader, dir }
    }
    fn call(&self, args: &[&str]) -> String {
        git(&self.dir, args)
    }
    fn file(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.dir.join(name), bytes).unwrap();
    }
    fn base(&self) -> (Identity, Basis) {
        let (id, s) = snapshot(&self.reader, &self.dir);
        (id, basis(&s))
    }
    fn review(&self, query: Query) -> (Identity, Basis, String) {
        let (id, mut b) = self.base();
        let (_, Data::Preview(patch)) = read(&self.reader, &self.dir, Some(&id), query).unwrap()
        else {
            panic!()
        };
        let text = patch.text.clone();
        b.patch = Some((44, Arc::new(patch)));
        (id, b, text)
    }
    fn plan(&self, id: &Identity, base: &Basis, w: &Write) -> Preview {
        let Prepared::Confirm(plan) = prepare(&self.reader, id, base, w).unwrap() else {
            panic!()
        };
        plan
    }
    fn execute(&self, id: &Identity, base: &Basis, w: &Write) -> Result<Success, Problem> {
        let plan = self.plan(id, base, w);
        apply(&self.reader, id, base, w, &plan)
    }
    fn files(&self, action: Action, rows: &[usize]) -> Result<Success, Problem> {
        let (id, b) = self.base();
        self.execute(
            &id,
            &b,
            &request(Request::Files {
                action,
                rows: rows.to_vec(),
            }),
        )
    }
    fn bytes(&self, object: &str) -> Vec<u8> {
        let out = Command::new("git")
            .env_clear()
            .envs(environment(self.home.path()))
            .current_dir(&self.dir)
            .args(["cat-file", "blob", object])
            .output()
            .unwrap();
        assert!(out.status.success(), "{object}");
        out.stdout
    }
}

fn files(action: Action) -> Write {
    request(Request::Files {
        action,
        rows: vec![0],
    })
}

fn draft() -> Commit {
    Commit {
        message: "Synthetic subject\n\nBody".into(),
        amend: false,
        sign_off: false,
        sign: false,
        identity: Some(Author {
            name: "Fixture".into(),
            email: "fixture@example.invalid".into(),
        }),
    }
}

#[test]
fn bulk_stage_and_unstage_preserve_working_bytes_even_before_first_commit() {
    let c = Checkout::new();
    c.file(":(glob)*", "one");
    c.file("other", "two");
    c.file("unrelated", "three");
    c.files(Action::Stage, &[0, 1]).unwrap();
    assert_eq!(c.bytes("::(glob)*"), b"one");
    assert_eq!(c.bytes(":other"), b"two");
    assert_eq!(c.call(&["ls-files", "-z"]), ":(glob)*\0other\0");
    c.file("other", "edited");
    c.files(Action::Unstage, &[0, 1]).unwrap();
    assert!(c.call(&["ls-files"]).is_empty());
    assert_eq!(fs::read(c.dir.join("other")).unwrap(), b"edited");
}

#[test]
fn tracked_restore_and_trashing_are_distinct_actions() {
    let c = Checkout::new();
    c.file("tracked", "original");
    c.call(&["add", "--", "tracked"]);
    c.file("tracked", "changed");
    c.file("untracked", "new");
    let (id, b) = c.base();
    let discard = files(Action::Discard);
    let plan = c.plan(&id, &b, &discard);
    assert!(plan.destructive && plan.description.contains("tracked"));
    assert!(prepare(&c.reader, &id, &b, &files(Action::Delete)).is_err());
    apply(&c.reader, &id, &b, &discard, &plan).unwrap();
    assert_eq!(fs::read(c.dir.join("tracked")).unwrap(), b"original");
    let (id, b) = c.base();
    let deletion = request(Request::Files {
        action: Action::Delete,
        rows: vec![1],
    });
    let plan = c.plan(&id, &b, &deletion);
    assert!(plan.destructive && plan.description.contains("untracked"));
    apply(&c.reader, &id, &b, &deletion, &plan).unwrap();
    assert!(!c.dir.join("untracked").exists());
    assert_eq!(
        fs::read(c.home.path().join(".local/share/Trash/files/untracked")).unwrap(),
        b"new"
    );
}

#[test]
fn deletion_will_not_recurse_into_a_replacement_directory() {
    let c = Checkout::new();
    c.file("untracked", "new");
    let (id, b) = c.base();
    let deletion = files(Action::Delete);
    let plan = c.plan(&id, &b, &deletion);
    fs::remove_file(c.dir.join("untracked")).unwrap();
    fs::create_dir(c.dir.join("untracked")).unwrap();
    c.file("untracked/unseen", "preserved");
    assert!(apply(&c.reader, &id, &b, &deletion, &plan).is_err());
    assert_eq!(
        fs::read(c.dir.join("untracked/unseen")).unwrap(),
        b"preserved"
    );
}

#[test]
fn stale_index_lock_is_not_removed_or_retried() {
    let c = Checkout::new();
    c.file("one", "one");
    let (id, b) = c.base();
    let stage = files(Action::Stage);
    let plan = c.plan(&id, &b, &stage);
    c.file(".git/index.lock", "belongs to another writer");
    assert!(apply(&c.reader, &id, &b, &stage, &plan).is_err());
    assert_eq!(
        fs::read(c.dir.join(".git/index.lock")).unwrap(),
        b"belongs to another writer"
    );
    assert!(c.call(&["ls-files"]).is_empty());
}

#[test]
fn exact_rename_pair_is_unstaged_without_restoring_the_old_working_name() {
    let c = Checkout::new();
    c.file("old", "one");
    c.call(&["add", "--", "old"]);
    c.call(&["commit", "-m", "initial"]);
    c.call(&["mv", "--", "old", "new"]);
    c.files(Action::Unstage, &[0]).unwrap();
    assert_eq!(c.bytes(":old"), b"one");
    assert_eq!(fs::read(c.dir.join("new")).unwrap(), b"one");
    assert!(!c.dir.join("old").exists());
}

#[test]
fn a_slow_file_hash_within_the_status_deadline_is_not_a_concurrent_edit() {
    use std::os::unix::fs::PermissionsExt as _;
    let mut c = Checkout::new();
    c.file("notes", "ready to review\n");
    let dir = c.home.path();
    let script = dir.join("git");
    fs::write(
        &script,
        r#"#!/bin/sh
PATH=${PATH#*:}
case " $* " in
*" hash-object "*)
    if ! test -e "$HOME/delayed"; then
        touch "$HOME/delayed"
        sleep 1.1
    fi
    ;;
esac
exec git "$@"
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    let mut env = environment(dir);
    let path = &mut env.iter_mut().find(|(k, _)| k == "PATH").unwrap().1;
    *path =
        std::env::join_paths(std::iter::once(dir.to_owned()).chain(std::env::split_paths(path)))
            .unwrap();
    c.reader = Git::new(env);
    let (id, board) = c.base();
    assert!(dir.join("delayed").is_file());
    c.execute(&id, &board, &files(Action::Stage)).unwrap();
    assert_eq!(c.bytes(":notes"), b"ready to review\n");
}

#[test]
fn delete_folder_stops_at_the_reviewed_root_and_preserves_ignored_files() {
    let c = Checkout::new();
    fs::create_dir_all(c.dir.join("outer/remove/sub")).unwrap();
    c.file("outer/remove/sub/a", "new");
    c.files(Action::DeleteFolder(2), &[0]).unwrap();
    assert!(!c.dir.join("outer/remove").exists());
    assert!(c.dir.join("outer").is_dir());
    let trash = c.home.path().join(".local/share/Trash/files");
    assert_eq!(fs::read(trash.join("remove/sub/a")).unwrap(), b"new");
    fs::create_dir_all(c.dir.join("outer/keep")).unwrap();
    c.file(".git/info/exclude", "hidden");
    c.file("outer/keep/hidden", "ignored");
    c.file("outer/keep/new", "new");
    c.files(Action::DeleteFolder(2), &[0]).unwrap();
    assert_eq!(
        fs::read(c.dir.join("outer/keep/hidden")).unwrap(),
        b"ignored"
    );
    assert!(!c.dir.join("outer/keep/new").exists());
    assert_eq!(fs::read(trash.join("new")).unwrap(), b"new");
}

#[test]
fn nested_repository_is_reviewed_separately_and_restorable_with_ignored_files() {
    let c = Checkout::new();
    c.call(&["init", "-b", "main", "nested"]);
    c.file("nested/.git/info/exclude", "ignored");
    c.file("nested/ignored", "local");
    c.file("nested/untracked", "other");
    let (id, b) = c.base();
    assert_eq!(b.board.files[0].path, b"nested/");
    assert!(prepare(&c.reader, &id, &b, &files(Action::Delete)).is_err());
    let w = request(Request::TrashRepository(0));
    let plan = c.plan(&id, &b, &w);
    assert!(
        plan.destructive
            && plan.description.contains("ignored")
            && plan.description.contains(".git")
    );
    assert_eq!(plan.exclusive, [c.dir.join("nested").to_str().unwrap()]);
    apply(&c.reader, &id, &b, &w, &plan).unwrap();
    let saved = c.home.path().join(".local/share/Trash/files/nested");
    assert!(!c.dir.join("nested").exists());
    assert_eq!(fs::read(saved.join("ignored")).unwrap(), b"local");
    assert!(saved.join(".git/HEAD").is_file());
    fs::rename(saved, c.dir.join("nested")).unwrap();
    assert_eq!(
        c.call(&["-C", "nested", "symbolic-ref", "--short", "HEAD"])
            .trim(),
        "main"
    );
}

#[test]
fn nested_trash_refuses_replacement_and_shared_git_directories() {
    let c = Checkout::new();
    c.call(&["init", "-b", "main", "nested"]);
    let (id, b) = c.base();
    let w = request(Request::TrashRepository(0));
    let plan = c.plan(&id, &b, &w);
    fs::rename(c.dir.join("nested"), c.home.path().join("old")).unwrap();
    c.call(&["init", "-b", "main", "nested"]);
    assert!(apply(&c.reader, &id, &b, &w, &plan).is_err());
    assert!(c.dir.join("nested/.git").is_dir());
    fs::create_dir_all(c.dir.join("nested/.git/worktrees/sibling")).unwrap();
    let (id, b) = c.base();
    assert!(prepare(&c.reader, &id, &b, &w).is_err());
}

#[test]
fn unavailable_trash_never_turns_into_an_unlink() {
    let mut c = Checkout::new();
    c.file("untracked", "keep");
    let mut vars = environment(c.home.path());
    let blocked = c.home.path().join("blocked");
    fs::write(&blocked, "a file").unwrap();
    vars.push(("XDG_DATA_HOME".into(), blocked.into()));
    c.reader = Git::new(vars);
    assert!(c.files(Action::Delete, &[0]).is_err());
    assert_eq!(fs::read(c.dir.join("untracked")).unwrap(), b"keep");
}
